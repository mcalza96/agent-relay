//! Projection gather entry point: the gestion files as [`Proyeccion`].

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::lanzables::{resolver_espera, Proyeccion};

use super::cupo::{alertas_margen, cupo_de, registros_por_linea};
use super::diffs::Diffs;
use super::lineas::leer_lineas;
use super::lineas::{buzones_gestionados, leer_sesiones};
use super::recibos::{
    estados_cola, leer_cola, leer_recibos, leer_registro, pedido_para_ticket, pedidos_vivos,
    prs_mergeadas, recibos_por_ticket,
};
use super::rutas::repo_registrado;
use super::status::{celda, estado_escrito, filas_status, tickets_de_status};
use super::tickets::{
    datos_ticket, derivacion, es_sin_entrega, linea_integrada, siguiente_parte, ticket_de_pedido,
    Derivacion,
};

/// What the gather needs: the gestion, the optional machine registry, the
/// clock in local minutes, and the demand-memo directory (all resolved by the
/// caller; no env or clock reads in here).
pub struct Entrada<'a> {
    /// Gestion directory (holds `epic-*/STATUS.md` and `inbox/`).
    pub gestion: &'a Path,
    /// Machine registry dir (`casa/proyectos.toml`); `None` skips it.
    pub casa: Option<&'a Path>,
    /// Local minutes since midnight, for `hora:` (UTC wall clock natively).
    pub ahora_min: Option<u32>,
    /// Epoch seconds for the demand-memo freshness (caller's clock); `None`
    /// (unknown age) is demand, fail-closed like a missing memo.
    pub ahora_epoch: Option<f64>,
    /// `agent-relay-demanda-memo` dir for other gestiones' demand.
    pub memo_dir: &'a Path,
    /// `registros por línea` already resolved by the caller (the bridge reads
    /// them through the single reader); `None` reads `proyecto.toml` here.
    pub registros_linea: Option<BTreeSet<String>>,
    /// Request liveness (pid → `store.estado_recibo`) resolved by the caller
    /// through the single reader; `None` keeps the file-visible subset.
    /// The binary never recomputes liveness from sessions on its own: the
    /// caller owns the port and its doubles, like `cola.pedido_abierto`.
    pub estados: Option<BTreeMap<String, String>>,
}

/// Reads the whole projection for [`crate::lanzables::evaluar`].
pub fn leer<D: Diffs>(entrada: &Entrada, diffs: &D) -> Proyeccion {
    let gestion = entrada.gestion;
    let root = gestion.join("inbox");
    let filas = filas_status(gestion);
    let mut por_ticket: BTreeMap<String, Vec<Vec<String>>> = BTreeMap::new();
    for (_, ticket, celdas) in &filas {
        por_ticket
            .entry(ticket.clone())
            .or_default()
            .push(celdas.clone());
    }
    let mut cerrados = BTreeSet::new();
    let mut dropped = BTreeSet::new();
    for (ticket, filas_t) in &por_ticket {
        if filas_t
            .iter()
            .all(|c| estado_escrito(celda(c, 3)).as_deref() == Some("closed"))
        {
            cerrados.insert(ticket.clone());
        }
        if filas_t
            .iter()
            .all(|c| estado_escrito(celda(c, 3)).as_deref() == Some("dropped"))
        {
            dropped.insert(ticket.clone());
        }
    }
    let (archivados, _) = tickets_de_status(gestion);
    cerrados.extend(archivados);
    let recibos = leer_recibos(&root);
    for (ticket, datos) in recibos_por_ticket(&recibos) {
        if datos.get("status").and_then(|s| s.as_str()) == Some("closed") {
            cerrados.insert(ticket);
        }
    }
    let sesiones = leer_sesiones(&root);
    let pms = buzones_gestionados(&root, &sesiones);
    let lineas = leer_lineas(&root, diffs);
    let duenos: BTreeMap<String, String> = lineas
        .iter()
        .filter(|l| l.activa && !l.pm.is_empty())
        .map(|l| (l.nombre.clone(), l.pm.clone()))
        .collect();
    let mut integrados: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for datos in recibos.values() {
        let linea = datos.get("linea").and_then(|v| v.as_str()).unwrap_or("");
        if linea.is_empty() || !linea_integrada(datos) {
            continue;
        }
        if let Some(ticket) = datos.get("ticket").and_then(|v| v.as_str()) {
            if lineas.iter().any(|l| l.nombre == linea && l.activa) {
                integrados
                    .entry(linea.to_string())
                    .or_default()
                    .insert(ticket.to_string());
            }
        }
    }
    let cola = leer_cola(&root);
    let registros = leer_registro(&root);
    let estados = estados_cola(&root, &cola, &registros, &recibos, entrada.estados.as_ref());
    let vivos = pedidos_vivos(&registros, &estados);
    let merges = prs_mergeadas(&recibos);
    let decisiones = crate::contexto::decisiones_tomadas(gestion);
    let repo = repo_registrado(gestion, entrada.casa);
    let registros_linea = entrada
        .registros_linea
        .clone()
        .unwrap_or_else(|| registros_por_linea(&repo));
    let reglas = crate::contexto::congelamientos(gestion);
    let mut deriv: BTreeMap<String, Derivacion> = BTreeMap::new();
    for ticket in por_ticket.keys() {
        let d = derivacion(ticket, &recibos, diffs, gestion);
        if d == Derivacion::Cerrada {
            cerrados.insert(ticket.clone());
        }
        deriv.insert(ticket.clone(), d);
    }
    let conocidos: BTreeSet<String> = por_ticket.keys().cloned().collect::<BTreeSet<_>>();
    let conocidos: BTreeSet<String> = conocidos.union(&cerrados).cloned().collect();
    let repo_topes = crate::contexto::topes_r5(&repo);
    let cupo = cupo_de(entrada, &vivos, &registros, &estados, &root);
    let (semillas, hijos) = crate::launch_check::mapa_orden(gestion);
    let mut candidatos = Vec::new();
    for ticket in por_ticket.keys() {
        let filas_t = &por_ticket[ticket];
        // Written `open`/`pending`, plus `in progress` without receipts: the
        // board derives it to `pending` (`_filas_status` grafts
        // `estado_derivado` over DERIVADOS), and with no receipts or live
        // queue our `derivacion` stays `Abierta`. Receipts in main or open
        // PRs still exclude below via `deriv`.
        let Some(celdas) = filas_t.iter().find(|c| {
            matches!(
                estado_escrito(celda(c, 3)).as_deref(),
                Some("open") | Some("pending") | Some("in progress")
            )
        }) else {
            continue;
        };
        if deriv.get(ticket).copied().unwrap_or(Derivacion::Abierta) != Derivacion::Abierta {
            continue;
        }
        // A live request without a delivery grafts the row to `in progress`
        // (`estado_derivado`'s `vivos` loop over `_filas_status`): the ticket
        // stays out of the list even when its row still reads `pending`.
        if en_vuelo(&estados.1, &recibos, ticket) {
            continue;
        }
        let (archivos, linea_declarada) = datos_ticket(gestion, &repo, ticket);
        let depende = celda(celdas, 2).to_string();
        let celdas_texto = celdas.join(" ");
        let pedido = pedido_para_ticket(&cola, &estados, ticket);
        let (espera, avisar) = resolver_espera(
            &depende,
            &cerrados,
            &conocidos,
            &merges,
            &decisiones,
            &BTreeSet::new(),
            entrada.ahora_min,
        );
        let tocados: BTreeSet<String> = archivos
            .iter()
            .filter(|a| !registros_linea.contains(a.as_str()))
            .cloned()
            .collect();
        let congelado = crate::contexto::congelado(&reglas, &tocados, ticket);
        let parte_anterior = siguiente_parte(gestion, ticket, &recibos, diffs)
            .filter(|(_, anterior, _)| !anterior)
            .map(|(siguiente, _, _)| siguiente);
        candidatos.push(crate::lanzables::Candidato {
            ticket: ticket.clone(),
            lane: celda(celdas, 1).to_string(),
            // The ticket file's own `**Depende de:**`: the STATUS cell is
            // not the only source, and a dependency declared only there
            // must still block the launch (with its own motive).
            declarada: crate::proyeccion::tickets::depende_declarada(gestion, ticket),
            depende,
            celdas: celdas_texto,
            pedido_abierto: pedido,
            parte_anterior,
            espera,
            avisar,
            congelado,
            archivos,
            linea_declarada,
            semilla: semillas.contains(ticket),
            hijo: hijos.get(ticket).cloned(),
        });
    }
    let mut alertas: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for c in &candidatos {
        alertas.insert(
            c.ticket.clone(),
            alertas_margen(&repo, &repo_topes, &c.archivos),
        );
    }
    Proyeccion {
        candidatos,
        cerrados,
        dropped,
        pms,
        duenos,
        integrados,
        registros_linea,
        cupo,
        alertas,
    }
}

/// A live request without a delivery for `ticket` (`estado_derivado`'s
/// `vivos` loop): the row grafts to `in progress` and the ticket leaves the
/// list, like in main. Only caller-resolved states exclude here; the
/// file-visible subset never invents liveness on its own.
fn en_vuelo(
    registros: &[crate::cola_lanzar::EntradaCola],
    recibos: &BTreeMap<String, serde_json::Value>,
    ticket: &str,
) -> bool {
    let entregas = entregas_ids(recibos, ticket);
    registros.iter().any(|e| {
        e.ticket.as_deref() == Some(ticket)
            && !entregas.contains(e.id.as_str())
            && crate::cola_lanzar::VIVOS.contains(&e.estado.as_str())
    })
}

/// Ids with a delivery for `ticket` (receipt ticket or id-prefix match),
/// except the no-delivery ones (`records.SIN_ENTREGA`, like `entregas_de`).
fn entregas_ids<'a>(
    recibos: &'a BTreeMap<String, serde_json::Value>,
    ticket: &str,
) -> BTreeSet<&'a str> {
    recibos
        .iter()
        .filter(|(pid, d)| {
            !es_sin_entrega(d.get("status").and_then(|v| v.as_str()).unwrap_or(""))
                && (d.get("ticket").and_then(|v| v.as_str()) == Some(ticket)
                    || ticket_de_pedido(pid).as_deref() == Some(ticket))
        })
        .map(|(pid, _)| pid.as_str())
        .collect()
}

/// Launchable rows of one gestion, gathered and evaluated in one call
/// (the direct replacement of the old `plan.lanzables` bridge op).
#[must_use]
pub fn lanzables(entrada: &Entrada) -> Vec<crate::lanzables::Fila> {
    crate::lanzables::evaluar(&leer(entrada, &super::diffs::CacheDiffs::default()))
}

/// One non-final receipt with its owner and ticket (the direct
/// replacement of the old `plan.entregas_abiertas` bridge op).
pub struct EntregaAbierta {
    pub pid: String,
    pub ruta: std::path::PathBuf,
    pub datos: serde_json::Value,
    pub pm: Option<String>,
    pub ticket: Option<String>,
}

/// Non-final receipts of `root`: the pm and ticket come from the launch
/// log, falling back to the line owner.
#[must_use]
pub fn entregas_abiertas(root: &Path) -> Vec<EntregaAbierta> {
    let registros = leer_registro(root);
    let por_id: BTreeMap<&str, &serde_json::Value> = registros
        .iter()
        .filter_map(|e| Some((e.get("id")?.as_str()?, e)))
        .collect();
    let lineas = leer_lineas(root, &super::diffs::CacheDiffs::default());
    let mut duenas = BTreeMap::new();
    for l in lineas.iter().filter(|l| l.activa) {
        if !l.nombre.is_empty() && !l.pm.is_empty() {
            duenas.insert(l.nombre.clone(), l.pm.clone());
        }
    }
    let mut abiertas = Vec::new();
    let base = crate::receipt_base::base(root);
    for (pid, ruta, datos) in relay_log::recibos_con_ruta(base.as_ref(), root).unwrap_or_default() {
        if crate::proyeccion::tickets::es_final(
            datos.get("status").and_then(|v| v.as_str()).unwrap_or(""),
        ) {
            continue;
        }
        let clave = datos
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or(pid.as_str());
        let entry = por_id
            .get(clave)
            .copied()
            .unwrap_or(&serde_json::Value::Null);
        let pm = entry
            .get("pm")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .or_else(|| {
                datos
                    .get("linea")
                    .and_then(|v| v.as_str())
                    .and_then(|n| duenas.get(n).cloned())
            });
        let ticket = entry
            .get("ticket")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        abiertas.push(EntregaAbierta {
            pid,
            ruta,
            datos,
            pm,
            ticket,
        });
    }
    abiertas
}

/// Closed tickets for the launch view (`plan.oportunidades` cerrados as a
/// direct call): every ticket whose rows all read `closed`, plus tickets
/// integrated in `lineas` (active lines at `root`) and archived ones at
/// `gestion` (or at `root`'s parent when `root` is an inbox).
#[must_use]
pub fn cerrados_oportunidades(
    filas: &[(String, String, Vec<String>)],
    lineas: &[String],
    root: Option<&Path>,
    gestion: Option<&Path>,
) -> BTreeSet<String> {
    let mut por_ticket: BTreeMap<String, Vec<&Vec<String>>> = BTreeMap::new();
    for (_, ticket, celdas) in filas {
        por_ticket.entry(ticket.clone()).or_default().push(celdas);
    }
    let es_cerrada = |c: &[String]| estado_escrito(celda(c, 3)).as_deref() == Some("closed");
    let mut cerrados: BTreeSet<String> = por_ticket
        .iter()
        .filter(|(_, cs)| cs.iter().all(|c| es_cerrada(c)))
        .map(|(t, _)| t.clone())
        .collect();
    if let Some(root) = root {
        let lineas_leidas = leer_lineas(root, &super::diffs::CacheDiffs::default());
        let recibos = leer_recibos(root);
        for nombre in lineas {
            let activa = lineas_leidas
                .iter()
                .any(|l| &l.nombre == nombre && l.activa);
            if !activa {
                continue;
            }
            for ticket in por_ticket.keys() {
                let integrado = recibos.values().any(|d| {
                    d.get("linea").and_then(|v| v.as_str()) == Some(nombre.as_str())
                        && d.get("ticket").and_then(|v| v.as_str()) == Some(ticket.as_str())
                        && crate::proyeccion::tickets::linea_integrada(d)
                });
                if integrado {
                    cerrados.insert(ticket.clone());
                }
            }
        }
        let gestion_archivo: Option<PathBuf> = gestion.map(Path::to_path_buf).or_else(|| {
            (root.file_name().and_then(|n| n.to_str()) == Some("inbox"))
                .then(|| root.parent().map(Path::to_path_buf))
                .flatten()
        });
        if let Some(gestion) = gestion_archivo {
            let (archivados, _) = tickets_de_status(&gestion);
            cerrados.extend(
                archivados
                    .into_iter()
                    .filter(|t| !por_ticket.contains_key(t)),
            );
        }
    }
    cerrados
}

/// Still-open deps of a ticket (`plan.dependencias` as a direct call):
/// closed means `closed` rows plus archived tickets; without an open or
/// pending row there is nothing to wait for.
#[must_use]
pub fn dependencias_abiertas(gestion: &Path, ticket: &str) -> Vec<String> {
    let mut por_ticket: BTreeMap<String, Vec<Vec<String>>> = BTreeMap::new();
    for (_, id, celdas) in filas_status(gestion) {
        por_ticket.entry(id).or_default().push(celdas);
    }
    let es = |c: &[String], prefs: &[&str]| {
        estado_escrito(celda(c, 3)).is_some_and(|e| prefs.iter().any(|p| e == *p))
    };
    let mut cerrados: BTreeSet<String> = por_ticket
        .iter()
        .filter(|(_, cs)| cs.iter().all(|c| es(c, &["closed"])))
        .map(|(t, _)| t.clone())
        .collect();
    let (archivados, _) = tickets_de_status(gestion);
    cerrados.extend(
        archivados
            .into_iter()
            .filter(|t| !por_ticket.contains_key(t)),
    );
    let vacias: Vec<Vec<String>> = Vec::new();
    let vivas = por_ticket.get(ticket).unwrap_or(&vacias);
    let Some(primera) = vivas.iter().find(|c| es(c, &["open", "pending"])) else {
        return Vec::new();
    };
    let depende = celda(primera, 2);
    crate::lanzables::deps_crudos(depende, ticket)
        .into_iter()
        .filter(|d| !cerrados.contains(d))
        .collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    struct S;
    impl Diffs for S {
        fn nombres(&self, _: &str, _: &str) -> Vec<String> {
            Vec::new()
        }
        fn trabajo(&self, _: &str) -> Vec<String> {
            Vec::new()
        }
        fn revision(&self, _: &str, _: &str) -> Option<String> {
            None
        }
        fn is_on_main(&self, _: &str, _: &str) -> bool {
            false
        }
        fn is_ancestor(&self, _: &str, _: &str, _: &str) -> bool {
            false
        }
        fn principal(&self, _: &str) -> Option<String> {
            None
        }
    }
    /// Port of the Python part-order checks: parts run in declaration order.
    #[test]
    fn parts_follow_declaration_order() {
        let g = tempfile::tempdir().unwrap();
        let d = g.path().join("epic-x/tickets");
        std::fs::create_dir_all(&d).unwrap();
        let t = "# T-9\n\n## Partes\n\n- p1\n- p2\n";
        std::fs::write(d.join("T-9.md"), t).unwrap();
        let p = g.path();
        let v: BTreeMap<String, serde_json::Value> = BTreeMap::new();
        let next = |r: &BTreeMap<String, serde_json::Value>| siguiente_parte(p, "T-9", r, &S);
        assert_eq!(next(&v), Some(("p1".into(), true, Vec::new())));
        let mut u = BTreeMap::new();
        u.insert(
            "r1".to_string(),
            serde_json::json!({"ticket": "T-9", "status": "delivered"}),
        );
        assert_eq!(next(&u), Some(("p2".into(), false, Vec::new())));
        assert_eq!(siguiente_parte(p, "OTRO", &u, &S), None);
    }
}
