//! Projection gather entry point: the gestion files as [`Proyeccion`].

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::lanzables::evaluar::Proyeccion;
use relay_engine_base::lanzables::espera::resolver_espera;
use relay_engine_base::proyeccion::status::{celda, estado_escrito, tickets_de_status};

use crate::proyeccion::cupo::cupo_de;
use crate::proyeccion::diffs::Diffs;
use crate::proyeccion::recibos::{
    estados_cola, pedido_para_ticket, prs_mergeadas, recibos_por_ticket,
};
use crate::proyeccion::tickets::{derivacion, es_sin_entrega, siguiente_parte, Derivacion};
use relay_core::status_table::board_rows;
use serde_json::Value;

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
    /// Request liveness (pid → `store.estado_recibo`) resolved by the caller;
    /// `None` keeps the file-visible subset.
    /// The binary never recomputes liveness from sessions on its own: the
    /// caller owns the port and its doubles.
    pub estados: Option<BTreeMap<String, String>>,
}

/// Board rows grouped by ticket.
fn por_ticket(filas: &[(String, String, Vec<String>)]) -> BTreeMap<String, Vec<Vec<String>>> {
    let mut por_ticket: BTreeMap<String, Vec<Vec<String>>> = BTreeMap::new();
    for (_, ticket, celdas) in filas {
        por_ticket
            .entry(ticket.clone())
            .or_default()
            .push(celdas.clone());
    }
    por_ticket
}

/// Reads the whole projection for [`crate::lanzables::evaluar`]: the
/// gather of the gestion (shared by the open [`crate::proyeccion::Pasada`]), the
/// caller's clock and the machine quota.
pub fn leer<D: Diffs>(entrada: &Entrada, diffs: &D) -> Proyeccion {
    let mut proyeccion = leer_sin_cupo(entrada, diffs);
    proyeccion.cupo = cupo_de(entrada, &entrada.gestion.join("inbox"));
    proyeccion
}

/// [`leer`] without the machine quota, for readers that evaluate before
/// the quota (another gestion's demand): its `cupo` admits.
pub(crate) fn leer_sin_cupo<D: Diffs>(entrada: &Entrada, diffs: &D) -> Proyeccion {
    reunion(entrada, diffs).con_reloj(entrada.ahora_min)
}

/// The gather of `entrada`: the open pass's when the caller resolved no
/// liveness of its own (`estados`), recomputed when its inputs changed.
fn reunion<D: Diffs>(entrada: &Entrada, diffs: &D) -> std::rc::Rc<Reunion> {
    if entrada.estados.is_none() {
        if let Some(pasada) = crate::proyeccion::CacheDiffs::en_pasada(entrada.gestion) {
            let huella = relay_engine_base::proyeccion::huella::entradas(entrada.gestion);
            return pasada.reunion(huella, || reunir(entrada.gestion, None, diffs));
        }
    }
    std::rc::Rc::new(reunir(entrada.gestion, entrada.estados.as_ref(), diffs))
}

/// The launch view of `gestion` for one reader: the pass's shared gather
/// when one is open, else a fresh one. The single reader of the closed,
/// dropped and discarded facts (dependencies ask here, never again).
pub fn vista(gestion: &Path) -> std::rc::Rc<Reunion> {
    let memo = relay_engine_base::contexto::memo_dir();
    let entrada = Entrada {
        gestion,
        casa: None,
        ahora_min: None,
        ahora_epoch: None,
        memo_dir: &memo,
        estados: None,
    };
    reunion(
        &entrada,
        &crate::proyeccion::diffs::CacheDiffs::persistente(gestion),
    )
}

/// The clock-free gather of one gestion: the projection before the
/// caller's clock (`hora:` waits) and the machine quota, plus what the
/// clock needs to resolve the waits again.
pub struct Reunion {
    /// Waits resolved without a clock; `cupo` admits.
    proyeccion: Proyeccion,
    conocidos: BTreeSet<String>,
    merges: BTreeSet<u64>,
    decisiones: BTreeSet<String>,
    /// Tickets whose every receipt is terminal without a delivery: the
    /// order was discarded (or superseded) and nothing newer runs.
    discarded: BTreeSet<String>,
}

impl Reunion {
    /// The projection with the waits resolved at `ahora_min`.
    fn con_reloj(&self, ahora_min: Option<u32>) -> Proyeccion {
        let mut proyeccion = self.proyeccion.clone();
        if ahora_min.is_some() {
            for c in &mut proyeccion.candidatos {
                (c.espera, c.avisar) = resolver_espera(
                    &c.depende,
                    &proyeccion.cerrados,
                    &self.conocidos,
                    &self.merges,
                    &self.decisiones,
                    &BTreeSet::new(),
                    ahora_min,
                );
            }
        }
        proyeccion
    }

    /// Tickets closed for dependency filtering (see
    /// [`Proyeccion::cerradas_para`]): the one set `lanzables` reads.
    pub(crate) fn cerradas_para(&self) -> BTreeSet<String> {
        self.proyeccion.cerradas_para()
    }

    /// Whether `ticket` exists for the launch view (a board row, closed or
    /// archived): a missing dependency is a typo, not a wait.
    pub(crate) fn conoce(&self, ticket: &str) -> bool {
        self.conocidos.contains(ticket)
    }

    /// Whether the latest attempt of `ticket` was discarded (or superseded)
    /// with nothing newer running: the one case a queued order waits on and
    /// still asks the supervisor about.
    pub fn descartado(&self, ticket: &str) -> bool {
        self.discarded.contains(ticket)
    }
}

/// Reads every gestion file the projection needs, once.
fn reunir<D: Diffs>(
    gestion: &Path,
    estados_vivos: Option<&BTreeMap<String, String>>,
    diffs: &D,
) -> Reunion {
    relay_engine_base::proyeccion::conteo::anotar("leer", gestion);
    let root = gestion.join("inbox");
    let filas = board_rows(gestion);
    let por_ticket = por_ticket(&filas);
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
    let recibos = relay_log::receipts_at(&root);
    for (ticket, datos) in recibos_por_ticket(&recibos) {
        if datos.get("status").and_then(|s| s.as_str()) == Some("closed") {
            cerrados.insert(ticket);
        }
    }
    let discarded = discarded_tickets(&recibos);
    let cola = relay_log::queue_at(&root);
    let registros = relay_log::launches_at(&root);
    let estados = estados_cola(&root, &cola, &registros, &recibos, estados_vivos);
    let merges = prs_mergeadas(&recibos);
    let decisiones = relay_engine_base::contexto::decisiones_tomadas(gestion);
    // A pending order behind open predecessors is neither an open request
    // nor work in progress: the board keeps reading its dependency
    // (DEPENDIENTE-SE-LANZA-SOLO) through the same check the launch uses.
    let cerradas_para = {
        let mut cerradas = cerrados.clone();
        cerradas.extend(dropped.iter().cloned());
        cerradas
    };
    // The known set of the launch view: a dependency that exists nowhere is
    // a typo, never a wait (`Reunion::conoce`).
    let conocidos: BTreeSet<String> = por_ticket
        .keys()
        .cloned()
        .collect::<BTreeSet<_>>()
        .union(&cerrados)
        .cloned()
        .collect();
    let esperando: BTreeSet<String> = cola
        .iter()
        .filter(|e| e.suffix == ".json")
        .filter(|e| {
            let ticket = e.data.get("ticket").and_then(Value::as_str).unwrap_or("");
            let exenta = por_ticket.get(ticket).is_some_and(|filas| {
                filas
                    .iter()
                    .any(|c| crate::launch_check::cites_exception(&c.join(" ")))
            });
            !exenta
                && !crate::launch_check::open_predecessors_in(
                    &cerradas_para,
                    &|d| conocidos.contains(d),
                    gestion,
                    ticket,
                    &filas,
                )
                .is_empty()
        })
        .filter_map(|e| {
            e.data
                .get("id")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| e.name.strip_suffix(&e.suffix).map(str::to_string))
        })
        .collect();
    let mut deriv: BTreeMap<String, Derivacion> = BTreeMap::new();
    for ticket in por_ticket.keys() {
        let d = derivacion(ticket, &recibos, diffs, gestion, &esperando);
        if d == Derivacion::Cerrada {
            cerrados.insert(ticket.clone());
        }
        deriv.insert(ticket.clone(), d);
    }
    let (semillas, hijos) = crate::launch_check::mapa_orden(gestion);
    let mut candidatos = Vec::new();
    for ticket in por_ticket.keys() {
        let filas_t = &por_ticket[ticket];
        // Written `open`/`pending`, plus `in progress` without receipts:
        // with no receipts or live queue `derivacion` stays `Abierta`.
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
        // A live request without a delivery keeps the ticket out even when
        // its row still reads `pending`.
        if en_vuelo(&estados.1, &recibos, ticket) {
            continue;
        }
        let depende = celda(celdas, 2).to_string();
        let celdas_texto = celdas.join(" ");
        let pedido = pedido_para_ticket(&cola, &estados, ticket, &esperando);
        let (espera, avisar) = resolver_espera(
            &depende,
            &cerrados,
            &conocidos,
            &merges,
            &decisiones,
            &BTreeSet::new(),
            None,
        );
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
            congelado: None,
            semilla: semillas.contains(ticket),
            hijo: hijos.get(ticket).cloned(),
        });
    }
    let alertas: BTreeMap<String, Vec<String>> = candidatos
        .iter()
        .map(|c| (c.ticket.clone(), Vec::new()))
        .collect();
    Reunion {
        proyeccion: Proyeccion {
            candidatos,
            cerrados,
            dropped,
            cupo: crate::lanzables::Cupo {
                puede: true,
                motivo: None,
            },
            alertas,
        },
        conocidos,
        merges,
        decisiones,
        discarded,
    }
}

/// Tickets whose latest attempt is terminal without a delivery: the order
/// was discarded (or superseded) and nothing newer runs. Attempts are
/// ordered by `(created, id)`, the order `devolucion::previas` reads, so an
/// older delivered part never hides a discarded one, and a delivery after a
/// discard keeps the ticket out. A review round is never an attempt of the
/// ticket it reviews: it carries that ticket but delivers nothing, so its
/// discard neither discards the ticket nor hides a real one.
fn discarded_tickets(recibos: &BTreeMap<String, Value>) -> BTreeSet<String> {
    let mut ultimo: BTreeMap<&str, ((&str, &str), &str)> = BTreeMap::new();
    for (id, datos) in recibos {
        if crate::revisores::es_revision(datos) {
            continue;
        }
        let Some(ticket) = datos.get("ticket").and_then(Value::as_str) else {
            continue;
        };
        let estado = relay_log::consultas::normalizar(
            datos.get("status").and_then(Value::as_str).unwrap_or(""),
        );
        let clave = (
            datos.get("created").and_then(Value::as_str).unwrap_or(""),
            id.as_str(),
        );
        if ultimo
            .get(ticket)
            .is_none_or(|(actual, _)| clave >= *actual)
        {
            ultimo.insert(ticket, (clave, estado));
        }
    }
    ultimo
        .into_iter()
        .filter(|(_, (_, estado))| matches!(*estado, "discarded" | "superseded"))
        .map(|(ticket, _)| ticket.to_string())
        .collect()
}

/// A live request without a delivery for `ticket`: only caller-resolved
/// states exclude here; the file-visible subset never invents liveness.
fn en_vuelo(
    registros: &[relay_engine_base::cola_lanzar::EntradaCola],
    recibos: &BTreeMap<String, serde_json::Value>,
    ticket: &str,
) -> bool {
    let entregas = entregas_ids(recibos, ticket);
    registros.iter().any(|e| {
        e.ticket.as_deref() == Some(ticket)
            && !entregas.contains(e.id.as_str())
            && relay_engine_base::cola_lanzar::VIVOS.contains(&e.estado.as_str())
    })
}

/// Ids with a delivery for `ticket` (receipt ticket or id-prefix match),
/// except the no-delivery ones.
fn entregas_ids<'a>(
    recibos: &'a BTreeMap<String, serde_json::Value>,
    ticket: &str,
) -> BTreeSet<&'a str> {
    recibos
        .iter()
        .filter(|(pid, d)| {
            !es_sin_entrega(d.get("status").and_then(|v| v.as_str()).unwrap_or(""))
                && (d.get("ticket").and_then(|v| v.as_str()) == Some(ticket)
                    || relay_core::ticket_id::ticket_de_pedido(pid).as_deref() == Some(ticket))
        })
        .map(|(pid, _)| pid.as_str())
        .collect()
}

/// Launchable rows of one gestion, gathered and evaluated in one call.
#[must_use]
pub fn lanzables(entrada: &Entrada) -> Vec<crate::lanzables::Fila> {
    crate::lanzables::evaluar(&leer(
        entrada,
        &crate::proyeccion::diffs::CacheDiffs::persistente(entrada.gestion),
    ))
}

/// One non-final receipt with its owner and ticket.
pub struct EntregaAbierta {
    pub pid: String,
    pub ruta: std::path::PathBuf,
    pub datos: serde_json::Value,
    pub pm: Option<String>,
    pub ticket: Option<String>,
}

/// Non-final receipts of `root`: the pm and ticket come from the launch log.
#[must_use]
pub fn entregas_abiertas(root: &Path) -> Vec<EntregaAbierta> {
    let registros = relay_log::launches_at(root);
    let por_id: BTreeMap<&str, &serde_json::Value> = registros
        .iter()
        .filter_map(|e| Some((e.get("id")?.as_str()?, e)))
        .collect();
    let mut abiertas = Vec::new();
    let base = relay_engine_base::receipt_base::base(root);
    for (pid, ruta, datos) in
        relay_log::receipts_with_paths(base.as_ref(), root).unwrap_or_default()
    {
        if relay_log::consultas::es_final(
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
        let pm = entry.get("pm").and_then(|v| v.as_str()).map(str::to_string);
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

/// The boards read once for every dependency question of a pass: the live
/// rows by ticket and the closed set (`closed` rows plus archived tickets).
/// The motor asks for each launched attempt; reading every STATUS per
/// attempt was half of its CPU (12 attempts, 2026-12-17).
pub struct Dependencias {
    por_ticket: BTreeMap<String, Vec<Vec<String>>>,
    cerrados: BTreeSet<String>,
}

impl Dependencias {
    /// One read of the boards and the archive under `gestion`.
    #[must_use]
    pub fn leer(gestion: &Path) -> Self {
        let por_ticket = por_ticket(&board_rows(gestion));
        let mut cerrados: BTreeSet<String> = por_ticket
            .iter()
            .filter(|(_, cs)| cs.iter().all(|c| fila_es(c, &["closed"])))
            .map(|(t, _)| t.clone())
            .collect();
        let (archivados, _) = tickets_de_status(gestion);
        cerrados.extend(
            archivados
                .into_iter()
                .filter(|t| !por_ticket.contains_key(t)),
        );
        Self {
            por_ticket,
            cerrados,
        }
    }

    /// Still-open deps of `ticket`: without an open or pending row there is
    /// nothing to wait for.
    #[must_use]
    pub fn abiertas(&self, ticket: &str) -> Vec<String> {
        let Some(primera) = self
            .por_ticket
            .get(ticket)
            .and_then(|vivas| vivas.iter().find(|c| fila_es(c, &["open", "pending"])))
        else {
            return Vec::new();
        };
        relay_engine_base::lanzables::deps::deps_crudos(celda(primera, 2), ticket)
            .into_iter()
            .filter(|d| !self.cerrados.contains(d))
            .collect()
    }
}

/// Whether the written state of row `c` is one of `prefs`.
fn fila_es(c: &[String], prefs: &[&str]) -> bool {
    estado_escrito(celda(c, 3)).is_some_and(|e| prefs.iter().any(|p| e == *p))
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
        fn is_on_main(&self, _: &str, _: &str) -> bool {
            false
        }
    }
    /// Parts run in declaration order.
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

    /// A discarded review round is not the ticket's latest attempt: it
    /// carries the reviewed ticket, and the delivered dev receipt stands.
    #[test]
    fn a_discarded_review_round_does_not_discard_the_ticket() {
        let mut recibos = BTreeMap::from([
            (
                "T-1--PM-x--20261220000000-1".to_string(),
                serde_json::json!({"id": "T-1--PM-x--20261220000000-1", "ticket": "T-1", "status": "delivered", "created": "2026-12-20T00:00:00Z"}),
            ),
            (
                "REV-T-1--0123456789ab--inverso".to_string(),
                serde_json::json!({"id": "REV-T-1--0123456789ab--inverso", "rol": "revisor", "ticket": "T-1", "status": "descartado", "created": "2026-12-20T01:00:00Z"}),
            ),
        ]);
        assert!(discarded_tickets(&recibos).is_empty());
        // The dev's own discard after the delivery still counts.
        recibos.insert(
            "T-1--PM-x--20261220020000-1".to_string(),
            serde_json::json!({"id": "T-1--PM-x--20261220020000-1", "ticket": "T-1", "status": "discarded", "created": "2026-12-20T02:00:00Z"}),
        );
        assert_eq!(
            discarded_tickets(&recibos),
            BTreeSet::from(["T-1".to_string()])
        );
        // Nor does a later review round hide the dev's own discard: T-2 was
        // discarded, and its (non-discarded) review round came after it.
        recibos.insert(
            "T-2--PM-x--20261220000000-1".to_string(),
            serde_json::json!({"id": "T-2--PM-x--20261220000000-1", "ticket": "T-2", "status": "discarded", "created": "2026-12-20T00:00:00Z"}),
        );
        recibos.insert(
            "REV-T-2--0123456789ab--inverso".to_string(),
            serde_json::json!({"id": "REV-T-2--0123456789ab--inverso", "rol": "revisor", "ticket": "T-2", "status": "delivered", "created": "2026-12-20T03:00:00Z"}),
        );
        assert_eq!(
            discarded_tickets(&recibos),
            BTreeSet::from(["T-1".to_string(), "T-2".to_string()])
        );
    }
}
