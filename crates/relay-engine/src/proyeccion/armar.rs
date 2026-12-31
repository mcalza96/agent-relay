//! Projection gather entry point: the gestion files as [`Proyeccion`].

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::lanzables::evaluar::Proyeccion;
use relay_engine_base::lanzables::espera::{resolver_espera, Espera};
use relay_engine_base::proyeccion::status::{celda, estado_escrito, tickets_de_status};

use relay_engine_base::vida_lecturas::Lecturas;

use crate::proyeccion::cupo::{cupo_de, cupo_de_con};
use crate::proyeccion::diffs::Diffs;
use crate::proyeccion::recibos::{
    estados_cola, pedido_para_ticket_idx, prs_mergeadas, recibos_por_ticket, IndicesPedido,
};
use crate::proyeccion::tickets::{derivacion_de, siguiente_parte_de, Derivacion};
use relay_core::status_table::board_rows;
use serde_json::Value;

/// What the gather needs: the gestion, the optional machine registry and
/// the clock in local minutes (all resolved by the caller; no env or clock
/// reads in here).
pub struct Entrada<'a> {
    /// Gestion directory (holds `epic-*/STATUS.md` and `inbox/`).
    pub gestion: &'a Path,
    /// Machine registry dir (`casa/proyectos.toml`); `None` skips it.
    pub casa: Option<&'a Path>,
    /// Local minutes since midnight, for `hora:` (UTC wall clock natively).
    pub ahora_min: Option<u32>,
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
    leer_con(entrada, diffs, None)
}

/// [`leer`] reusing a read the caller already made of this gestion
/// (`relay estado`): the gather and the machine quota answer from it
/// instead of enumerating receipts and queue again.
pub fn leer_con<D: Diffs>(entrada: &Entrada, diffs: &D, lecturas: Option<&Lecturas>) -> Proyeccion {
    let root = entrada.gestion.join("inbox");
    let mut proyeccion = reunion_con(entrada, diffs, lecturas)
        .con_reloj(entrada.ahora_min, entrada.estados.is_some());
    proyeccion.cupo = match lecturas {
        Some(leido) => cupo_de_con(entrada, &root, Some(leido)),
        None => cupo_de(entrada, &root),
    };
    proyeccion
}

/// The gather of `entrada`: the open pass's when the caller resolved no
/// liveness of its own (`estados`), recomputed when its inputs changed.
fn reunion_con<D: Diffs>(
    entrada: &Entrada,
    diffs: &D,
    lecturas: Option<&Lecturas>,
) -> std::rc::Rc<Reunion> {
    if entrada.estados.is_none() {
        if let Some(pasada) = crate::proyeccion::CacheDiffs::en_pasada(entrada.gestion) {
            let huella = relay_engine_base::proyeccion::huella::entradas(entrada.gestion);
            return pasada.reunion(huella, || reunir(entrada.gestion, None, diffs, None));
        }
    }
    // Fingerprint before gathering (LANZAR-CPU-PERFIL): a write landing
    // while `reunir` reads must not be stored under the new fingerprint
    // with data read before it; the next reader then re-gathers.
    let pasada = crate::proyeccion::CacheDiffs::en_pasada(entrada.gestion);
    let huella = pasada
        .as_ref()
        .map(|_| relay_engine_base::proyeccion::huella::entradas(entrada.gestion));
    let reunion = std::rc::Rc::new(reunir(
        entrada.gestion,
        entrada.estados.as_ref(),
        diffs,
        lecturas,
    ));
    // One gather per pass (LANZAR-CPU-PERFIL): a caller that resolved the
    // liveness states itself still seeds the pass, so the file-visible
    // readers of the same corrida (the launch check's wait) reuse this
    // gather instead of re-reading every receipt. Seeding is safe
    // because the gather keeps both answers: the caller's candidates
    // apart (`Reunion::candidatos_vivos`, served only to a caller that
    // resolved states) and the file-visible ones (`descartado` included)
    // unchanged for every other reader of the pass. The fingerprint
    // decides reuse at each read, so a write in between (an enqueue)
    // gathers again; an existing entry under the same fingerprint is kept.
    if let (Some(pasada), Some(huella)) = (pasada, huella) {
        pasada.sembrar_reunion(huella, &reunion);
    }
    reunion
}

/// The launch view of `gestion` for one reader: the pass's shared gather
/// when one is open, else a fresh one. The single reader of the closed,
/// dropped and discarded facts (dependencies ask here, never again).
pub fn vista(gestion: &Path) -> std::rc::Rc<Reunion> {
    let entrada = Entrada {
        gestion,
        casa: None,
        ahora_min: None,
        estados: None,
    };
    reunion_con(
        &entrada,
        &crate::proyeccion::diffs::CacheDiffs::persistente(gestion),
        None,
    )
}

/// The clock-free gather of one gestion: the projection before the
/// caller's clock (`hora:` waits) and the machine quota, plus what the
/// clock needs to resolve the waits again.
pub struct Reunion {
    /// Waits resolved without a clock; `cupo` admits. Its candidates are
    /// always the file-visible ones, whatever the gathering caller
    /// resolved.
    proyeccion: Proyeccion,
    /// Candidates under the gathering caller's resolved liveness, when
    /// it resolved any; served only to such a caller (`con_reloj`).
    candidatos_vivos: Option<Vec<crate::lanzables::Candidato>>,
    conocidos: BTreeSet<String>,
    merges: BTreeSet<u64>,
    decisiones: BTreeSet<String>,
    /// Unfinished tickets whose latest attempt was discarded (or
    /// superseded) and that no other order holds open.
    discarded: BTreeSet<String>,
}

impl Reunion {
    /// The projection with the waits resolved at `ahora_min`. A caller
    /// that resolved liveness itself (`con_estados`) gets its own
    /// candidates; everyone else gets the file-visible ones.
    fn con_reloj(&self, ahora_min: Option<u32>, con_estados: bool) -> Proyeccion {
        let mut proyeccion = self.proyeccion.clone();
        if con_estados {
            if let Some(vivos) = &self.candidatos_vivos {
                proyeccion.candidatos = vivos.clone();
            }
        }
        if ahora_min.is_some() {
            for c in &mut proyeccion.candidatos {
                (c.espera, c.avisar) = self.resolve_waits(&c.depende, ahora_min);
            }
        }
        proyeccion
    }

    /// The `espera:` conditions of a `Depends on` cell, resolved against
    /// this view at `ahora_min`, and its `al-cumplirse:` target.
    pub(crate) fn resolve_waits(
        &self,
        depende: &str,
        ahora_min: Option<u32>,
    ) -> (Vec<Espera>, Option<String>) {
        resolver_espera(
            depende,
            &self.proyeccion.cerrados,
            &self.conocidos,
            &self.merges,
            &self.decisiones,
            ahora_min,
        )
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
    /// and no other order of the ticket is open: the one case a queued order waits on and
    /// still asks the supervisor about.
    pub fn descartado(&self, ticket: &str) -> bool {
        self.discarded.contains(ticket)
    }
}

/// Per-ticket receipt indexes over one readings' receipts: the first by
/// the receipt's `ticket` field alone, the same rule `derivacion` filters
/// by, so a prefix-only receipt cannot close its ticket here while
/// staying invisible there; the delivered ids keep the union rule
/// (receipt ticket or id prefix), as in main.
type RecibosPorCampo<'a> = BTreeMap<String, Vec<(&'a String, &'a Value)>>;
type EntregasIdsPorTicket = BTreeMap<String, BTreeSet<String>>;

fn indices_recibos(
    recibos: &BTreeMap<String, Value>,
) -> (RecibosPorCampo<'_>, EntregasIdsPorTicket) {
    let mut por_campo: RecibosPorCampo<'_> = BTreeMap::new();
    let mut entregas_ids: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (pid, datos) in recibos {
        let de_campo = datos.get("ticket").and_then(Value::as_str);
        let de_prefijo = relay_core::ticket_id::ticket_de_pedido(pid);
        if let Some(t) = de_campo {
            por_campo
                .entry(t.to_string())
                .or_default()
                .push((pid, datos));
        }
        if !relay_log::consultas::es_sin_entrega(
            datos.get("status").and_then(|v| v.as_str()).unwrap_or(""),
        ) {
            for t in [de_campo, de_prefijo.as_deref()].into_iter().flatten() {
                entregas_ids
                    .entry(t.to_string())
                    .or_default()
                    .insert(pid.clone());
            }
        }
    }
    (por_campo, entregas_ids)
}

/// Reads every gestion file the projection needs, once.
fn reunir<D: Diffs>(
    gestion: &Path,
    estados_vivos: Option<&BTreeMap<String, String>>,
    diffs: &D,
    lecturas: Option<&Lecturas>,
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
    // The one receipts enumeration and queue read, from the caller's
    // snapshot when it made one (`relay estado`); fresh otherwise.
    let recibos_propios;
    let recibos: &BTreeMap<String, Value> = match lecturas {
        Some(leido) => leido.recibos_por_id(),
        None => {
            relay_engine_base::proyeccion::conteo::anotar("recibos", gestion);
            recibos_propios = relay_log::receipts_at(&root);
            &recibos_propios
        }
    };
    for (ticket, datos) in recibos_por_ticket(recibos) {
        if datos.get("status").and_then(|s| s.as_str()) == Some("closed") {
            cerrados.insert(ticket);
        }
    }
    let cola_propios;
    let cola: &[relay_log::QueueEntry] = match lecturas {
        Some(leido) => leido.cola_entradas(),
        None => {
            relay_engine_base::proyeccion::conteo::anotar("cola", gestion);
            cola_propios = relay_log::queue_at(&root);
            &cola_propios
        }
    };
    let registros = relay_log::launches_at(&root);
    let estados = estados_cola(&root, cola, &registros, recibos, estados_vivos);
    let merges = prs_mergeadas(recibos);
    let decisiones = relay_engine_base::contexto::decisiones_tomadas(gestion);
    // Receipts indexed by ticket once (LANZAR-CPU-PERFIL): the derivation,
    // in-flight and next-part questions read their ticket's receipts only,
    // instead of scanning every receipt per board ticket.
    let (recibos_del_ticket, entregas_ids_por_ticket) = indices_recibos(recibos);
    let indices_pedido = IndicesPedido::armar(cola, &estados);
    // File-visible twin of the queue indexes, derived from the same
    // readings: the pass readers that resolve no liveness of their own
    // (`vista`'s `descartado`, a later file-visible `leer`) must keep
    // seeing these answers even when this gather seeds the pass.
    let estados_sin;
    let indices_sin_local;
    let indices_sin: &IndicesPedido = if estados_vivos.is_none() {
        &indices_pedido
    } else {
        estados_sin = estados_cola(&root, cola, &registros, recibos, None);
        indices_sin_local = IndicesPedido::armar(cola, &estados_sin);
        &indices_sin_local
    };
    let base_proyeccion = relay_engine_base::receipt_base::base(&root);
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
        let propios: &[(&String, &Value)] = recibos_del_ticket
            .get(ticket)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let d = derivacion_de(ticket, propios, diffs, gestion, &esperando);
        if d == Derivacion::Cerrada {
            cerrados.insert(ticket.clone());
        }
        deriv.insert(ticket.clone(), d);
    }
    let (semillas, hijos) = crate::launch_check::mapa_orden(gestion);
    // Candidates over one readings' indexes: the file-visible ones are
    // the gather's (`proyeccion`); the caller's resolved-liveness ones
    // ride apart so seeding the pass cannot change what a file-visible
    // reader of the same pass sees (LANZAR-CPU-PERFIL).
    let candidatos_de = |indices: &IndicesPedido| -> Vec<crate::lanzables::Candidato> {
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
            let sin_entregas: BTreeSet<String> = BTreeSet::new();
            let ids_entrega = entregas_ids_por_ticket.get(ticket).unwrap_or(&sin_entregas);
            if indices.en_vuelo(ticket, ids_entrega) {
                continue;
            }
            let depende = celda(celdas, 2).to_string();
            let celdas_texto = celdas.join(" ");
            let pedido = pedido_para_ticket_idx(
                &root,
                base_proyeccion.as_ref(),
                indices,
                ticket,
                &esperando,
            );
            let (espera, avisar) =
                resolver_espera(&depende, &cerrados, &conocidos, &merges, &decisiones, None);
            let propios_vals: Vec<&Value> = recibos_del_ticket
                .get(ticket)
                .map(|v| v.iter().map(|(_, d)| *d).collect())
                .unwrap_or_default();
            let parte_anterior = siguiente_parte_de(gestion, ticket, &propios_vals, diffs)
                .filter(|(_, anterior, _)| !anterior)
                .map(|(siguiente, _, _)| siguiente);
            candidatos.push(crate::lanzables::Candidato {
                ticket: ticket.clone(),
                lane: celda(celdas, 1).to_string(),
                // The ticket file's own dependency header: the STATUS cell is
                // not the only source, and a dependency declared only there
                // must still block the launch (with its own motive).
                declarada: crate::proyeccion::tickets::depende_declarada(gestion, ticket),
                depende,
                celdas: celdas_texto,
                pedido_abierto: pedido,
                parte_anterior,
                espera,
                avisar,
                semilla: semillas.contains(ticket),
                hijo: hijos.get(ticket).cloned(),
            });
        }
        candidatos
    };
    let candidatos = candidatos_de(indices_sin);
    let candidatos_vivos = estados_vivos
        .is_some()
        .then(|| candidatos_de(&indices_pedido));
    // Another open order, or a return whose rework is on its way, still
    // carries the ticket: nothing for the supervisor to decide. An order
    // waiting on its own predecessor counts as open here. Over the
    // file-visible indexes: only `vista` readers ask `descartado`, and
    // they resolve no liveness of their own.
    let nadie: BTreeSet<String> = BTreeSet::new();
    let discarded = discarded_tickets(recibos)
        .into_iter()
        .filter(|t| por_ticket.contains_key(t) && !cerrados.contains(t))
        .filter(|t| {
            pedido_para_ticket_idx(&root, base_proyeccion.as_ref(), indices_sin, t, &nadie)
                .is_none()
        })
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
        },
        candidatos_vivos,
        conocidos,
        merges,
        decisiones,
        discarded,
    }
}

/// Tickets whose latest attempt is terminal without a delivery: the order
/// was discarded (or superseded). Attempts are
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

/// Launchable rows of one gestion, gathered and evaluated in one call.
#[must_use]
pub fn lanzables(entrada: &Entrada) -> Vec<crate::lanzables::Fila> {
    crate::lanzables::evaluar(&leer(
        entrada,
        &crate::proyeccion::diffs::CacheDiffs::persistente(entrada.gestion),
    ))
}

/// [`lanzables`] over a read the caller already made of this gestion:
/// the gather and the quota answer from it, without re-reading.
#[must_use]
pub fn lanzables_con(entrada: &Entrada, lecturas: &Lecturas) -> Vec<crate::lanzables::Fila> {
    crate::lanzables::evaluar(&leer_con(
        entrada,
        &crate::proyeccion::diffs::CacheDiffs::persistente(entrada.gestion),
        Some(lecturas),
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
    let base = relay_engine_base::receipt_base::base(root);
    let filas = relay_log::receipts_with_paths(base.as_ref(), root).unwrap_or_default();
    abiertas_de(root, filas)
}

/// [`entregas_abiertas`] over receipts already enumerated by the
/// caller (`relay estado`): the same non-final set, in path order,
/// without enumerating them again.
#[must_use]
pub fn entregas_abiertas_con(
    root: &Path,
    recibos: &BTreeMap<String, Value>,
) -> Vec<EntregaAbierta> {
    let mut filas: Vec<(String, std::path::PathBuf, Value)> = recibos
        .iter()
        .map(|(pid, datos)| {
            (
                pid.clone(),
                relay_log::live_receipt_path(root, pid),
                datos.clone(),
            )
        })
        .collect();
    filas.sort_by(|a, b| a.1.cmp(&b.1));
    abiertas_de(root, filas)
}

fn abiertas_de(
    root: &Path,
    filas: Vec<(String, std::path::PathBuf, Value)>,
) -> Vec<EntregaAbierta> {
    let registros = relay_log::launches_at(root);
    let por_id: BTreeMap<&str, &serde_json::Value> = registros
        .iter()
        .filter_map(|e| Some((e.get("id")?.as_str()?, e)))
        .collect();
    let mut abiertas = Vec::new();
    for (pid, ruta, datos) in filas {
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

/// One request refused at launch, as the blocked receipt records it: its
/// ticket, the recorded motive and the fix (`aviso::arreglo`).
pub struct RechazoVisible {
    pub ticket: String,
    pub pedido: String,
    pub motivo: String,
    pub arreglo: String,
}

/// Requests refused at launch and not yet relaunched or discarded: the
/// receipts still `blocked` with their recorded `error`, read from the
/// existing record. A relaunch supersedes the blocked receipt and a
/// discard closes it, so both stop answering here on their own.
#[must_use]
pub fn rechazados(root: &Path) -> Vec<RechazoVisible> {
    let recibos = relay_log::receipts_at(root);
    rechazados_de(root, &recibos)
}

/// [`rechazados`] over receipts already enumerated by the caller.
#[must_use]
pub fn rechazados_con(root: &Path, recibos: &BTreeMap<String, Value>) -> Vec<RechazoVisible> {
    rechazados_de(root, recibos)
}

fn rechazados_de(root: &Path, recibos: &BTreeMap<String, Value>) -> Vec<RechazoVisible> {
    recibos
        .iter()
        .filter_map(|(pid, datos)| {
            let status = datos.get("status").and_then(Value::as_str).unwrap_or("");
            if relay_log::consultas::normalizar(status) != "blocked" {
                return None;
            }
            let motivo = datos
                .get("error")
                .and_then(Value::as_str)
                .filter(|e| !e.is_empty())?;
            let ticket = datos
                .get("ticket")
                .and_then(Value::as_str)
                .filter(|t| !t.is_empty())
                .map_or_else(|| crate::launch_check::ticket_of(pid, None), str::to_string);
            if ticket.is_empty() {
                return None;
            }
            Some(RechazoVisible {
                ticket,
                pedido: pid.clone(),
                motivo: motivo.to_string(),
                arreglo: crate::lanzador::aviso::arreglo(root, datos),
            })
        })
        .collect()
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
        let next = |r: &BTreeMap<String, serde_json::Value>, ticket: &str| {
            let entregas: Vec<&serde_json::Value> = r
                .values()
                .filter(|d| d.get("ticket").and_then(|v| v.as_str()) == Some(ticket))
                .collect();
            siguiente_parte_de(p, ticket, &entregas, &S)
        };
        assert_eq!(next(&v, "T-9"), Some(("p1".into(), true, Vec::new())));
        let mut u = BTreeMap::new();
        u.insert(
            "r1".to_string(),
            serde_json::json!({"ticket": "T-9", "status": "delivered"}),
        );
        assert_eq!(next(&u, "T-9"), Some(("p2".into(), false, Vec::new())));
        assert_eq!(next(&u, "OTRO"), None);
    }

    /// A `closed` receipt without a `ticket` field (only the id prefix
    /// names its ticket) must not enter the derivation index: `derivacion`
    /// filters by the field alone, so indexing by prefix too would close
    /// the ticket here while `efectos_motor` keeps it open. The delivered
    /// ids keep the field-or-prefix union.
    #[test]
    fn closed_receipt_without_ticket_field_is_not_indexed_for_derivation() {
        let recibos: BTreeMap<String, serde_json::Value> = BTreeMap::from([
            (
                "SQ-1--PM-x--20261201000000-1".to_string(),
                serde_json::json!({"id": "SQ-1--PM-x--20261201000000-1", "status": "closed"}),
            ),
            (
                "OT-2--PM-x--20261201000000-1".to_string(),
                serde_json::json!({"id": "OT-2--PM-x--20261201000000-1", "ticket": "OT-2", "status": "delivered"}),
            ),
        ]);
        let (por_campo, entregas_ids) = indices_recibos(&recibos);
        assert!(
            !por_campo.contains_key("SQ-1"),
            "sin campo ticket, el recibo closed no cuenta para la derivación"
        );
        assert_eq!(por_campo.get("OT-2").map(Vec::len), Some(1));
        assert!(
            entregas_ids["SQ-1"].contains("SQ-1--PM-x--20261201000000-1"),
            "los ids de entrega sí conservan prefijo o campo"
        );
        assert!(entregas_ids["OT-2"].contains("OT-2--PM-x--20261201000000-1"));
        assert_eq!(
            derivacion_de(
                "SQ-1",
                por_campo.get("SQ-1").map(Vec::as_slice).unwrap_or(&[]),
                &S,
                std::path::Path::new("."),
                &BTreeSet::new()
            ),
            Derivacion::Abierta
        );
    }

    /// A fallen attempt delivers no part: it neither completes the declared
    /// `## Partes` nor reopens a ticket whose parts are all in main. Alone it
    /// still keeps the ticket out of the candidates.
    #[test]
    fn a_fallen_attempt_does_not_count_as_a_delivered_part() {
        let g = tempfile::tempdir().unwrap();
        let d = g.path().join("epic-x/tickets");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("T-1.md"), "# T-1\n").unwrap();
        std::fs::write(d.join("T-2.md"), "# T-2\n\n## Partes\n\n- p1\n- p2\n").unwrap();
        let verdict = |ticket: &str, receipts: &[&Value]| {
            let ids: Vec<String> = (0..receipts.len()).map(|n| format!("r{n}")).collect();
            let own: Vec<(&String, &Value)> = ids.iter().zip(receipts.iter().copied()).collect();
            derivacion_de(ticket, &own, &S, g.path(), &BTreeSet::new())
        };
        let closed = serde_json::json!({"status": "closed"});
        let superseded = serde_json::json!({"status": "superseded"});
        let fallen = serde_json::json!({"status": "sin_entrega"});
        let with_commit = serde_json::json!({"status": "sin_entrega", "commit": "039049d2b02d"});
        let returned = serde_json::json!({"status": "delivered", "commit": "039049d2b02d",
            "revision": {"veredicto": "devuelve", "commit": "039049d2b02d"}});

        assert_eq!(verdict("T-1", &[&fallen]), Derivacion::Excluida);
        assert_eq!(verdict("T-1", &[&returned, &fallen]), Derivacion::Excluida);
        assert_eq!(
            verdict("T-1", &[&superseded, &closed, &fallen]),
            Derivacion::Cerrada
        );
        assert_eq!(
            verdict("T-2", &[&closed, &closed, &fallen]),
            Derivacion::Cerrada
        );
        assert_eq!(
            verdict("T-2", &[&closed, &with_commit]),
            Derivacion::Cerrada
        );
        assert_eq!(verdict("T-2", &[&closed, &fallen]), Derivacion::Abierta);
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
