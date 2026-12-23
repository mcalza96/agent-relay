//! Launch queue, log records and delivery receipts with their states.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use relay_engine_base::cola_lanzar::EntradaCola;

// RUST-66 (3a/2): the receipt walk lives in relay-request::recibos so the
// request layer (lines, close) reads receipts without the engine.

pub(crate) fn recibos_por_ticket(
    recibos: &BTreeMap<String, serde_json::Value>,
) -> BTreeMap<String, &serde_json::Value> {
    let mut por_ticket = BTreeMap::new();
    for (id, datos) in recibos {
        if let Some(ticket) = datos.get("ticket").and_then(|v| v.as_str()) {
            por_ticket.entry(ticket.to_string()).or_insert_with(|| {
                let _ = id;
                datos
            });
        }
    }
    por_ticket
}

/// File-visible motor state of a queue entry (Python's no-port path, exact).
/// The stage is the `suffix` `relay-log` resolved for the entry
/// (FUENTE-UNICA-S2 item 4c), never re-derived from the file name here.
fn estado_de_entrada(
    entrada: &relay_log::QueueEntry,
    recibos: &BTreeMap<String, serde_json::Value>,
    ids_log: &BTreeSet<String>,
    procesados: &BTreeSet<String>,
) -> String {
    let datos = &entrada.data;
    let pid = datos.get("id").and_then(|v| v.as_str()).map_or_else(
        || {
            entrada
                .name
                .strip_suffix(&entrada.suffix)
                .unwrap_or(&entrada.name)
                .to_string()
        },
        str::to_string,
    );
    let ticket = datos.get("ticket").and_then(|v| v.as_str()).unwrap_or("");
    if let Some(recibo) = recibos.get(&pid) {
        if !(datos.get("session").and_then(|v| v.as_str()).is_some()
            && recibo.get("status").and_then(|v| v.as_str()) == Some("lanzado"))
        {
            return estado_de_recibo(recibo);
        }
    }
    let sufijo = |estado: relay_core::estado::Estado| relay_log::proyectar_recibo::sufijo(&estado);
    match entrada.suffix.as_str() {
        s if s == sufijo(relay_core::estado::Estado::Alta)
            || s == sufijo(relay_core::estado::Estado::Trabajando) =>
        {
            if entrada.suffix == sufijo(relay_core::estado::Estado::Alta) && ids_log.contains(&pid)
            {
                return "lanzado".to_string();
            }
            "encolado".to_string()
        }
        s if s == sufijo(relay_core::estado::Estado::Detenido) => "bloqueado".to_string(),
        s if s == sufijo(relay_core::estado::Estado::Descartado) => "descartado".to_string(),
        _ => {
            let sit = relay_log::consultas::normalizar(
                datos.get("status").and_then(|v| v.as_str()).unwrap_or(""),
            );
            if ["sin_entrega", "superseded"].contains(&sit) {
                return "descartado".to_string();
            }
            if sit == "closed" {
                return "cerrado".to_string();
            }
            let sid = datos.get("session").and_then(|v| v.as_str()).unwrap_or("");
            if procesados.contains(sid) && !sid.is_empty() {
                return "sin_entrega".to_string();
            }
            let _ = ticket;
            "lanzado".to_string()
        }
    }
}

/// Motor state from a receipt (no harness: `lanzado` stays open, fail-closed).
fn estado_de_recibo(recibo: &serde_json::Value) -> String {
    let sit = relay_log::consultas::normalizar(
        recibo.get("status").and_then(|v| v.as_str()).unwrap_or(""),
    );
    match sit {
        "encolado" | "blocked" | "lanzado" | "en_gate" => return sit.to_string(),
        "closed" => return "cerrado".to_string(),
        "superseded" => return "superseded".to_string(),
        "discarded" => return "descartado".to_string(),
        _ => {}
    }
    if recibo.get("excepcion").is_some() {
        return "excepcion".to_string();
    }
    if recibo.get("merged_at").is_some() {
        return "mergeado".to_string();
    }
    if let Some(pr) = recibo.get("pr").and_then(serde_json::Value::as_u64) {
        let _ = pr;
        if recibo
            .get("firmado")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
        {
            return "firmado".to_string();
        }
        return "registrado".to_string();
    }
    "entregado".to_string()
}

/// Sessions the reap already processed (FUENTE-UNICA-S7: the `aviso_dev`
/// table in `eventos.db`; the retired `.aviso-dev` file moves in once).
pub fn devs_procesados(root: &Path) -> BTreeSet<String> {
    relay_log::notice::devs_notified(root)
}

/// Queue entries and log records with their resolved states, in scan order.
///
/// `resueltos` (pid → `store.estado_recibo`, resolved by the caller through
/// the single reader) wins for log records: the binary never recomputes
/// liveness from sessions on its own. Without it the file-visible subset
/// below applies (native CLI, fail-closed: no receipt means queued).
pub(crate) fn estados_cola(
    root: &Path,
    cola: &[relay_log::QueueEntry],
    registros: &[serde_json::Value],
    recibos: &BTreeMap<String, serde_json::Value>,
    resueltos: Option<&BTreeMap<String, String>>,
) -> (Vec<EntradaCola>, Vec<EntradaCola>) {
    let ids_log: BTreeSet<String> = registros
        .iter()
        .filter_map(|e| e.get("id").and_then(|v| v.as_str()).map(str::to_string))
        .collect();
    let procesados = devs_procesados(root);
    let mut entradas = Vec::new();
    for entrada in cola {
        let datos = &entrada.data;
        let pid = datos.get("id").and_then(|v| v.as_str()).map_or_else(
            || {
                entrada
                    .name
                    .strip_suffix(&entrada.suffix)
                    .unwrap_or(&entrada.name)
                    .to_string()
            },
            str::to_string,
        );
        let estado = estado_de_entrada(entrada, recibos, &ids_log, &procesados);
        entradas.push(EntradaCola {
            id: pid,
            ticket: datos
                .get("ticket")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            estado,
        });
    }
    let mut regs = Vec::new();
    for e in registros {
        let id = e
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if let Some(resuelto) = resueltos.and_then(|m| m.get(&id)) {
            regs.push(EntradaCola {
                id,
                ticket: e.get("ticket").and_then(|v| v.as_str()).map(str::to_string),
                estado: resuelto.clone(),
            });
            continue;
        }
        let estado = match recibos.get(&id) {
            Some(r) => estado_de_recibo(r),
            // Sin recibo rige el estado del registro (`estado_recibo`, lado
            // file-visible): terminal escrito gana, procesado por el reap es
            // `sin_entrega`, y un registro sin sesión nunca arrancó
            // (M-2933, pedido nonato). Lo demás queda encolado
            // (fail-closed, sin puerto).
            None => {
                let sit = e.get("status").and_then(|v| v.as_str()).unwrap_or("");
                if sit == "closed" {
                    "cerrado".to_string()
                } else if relay_log::consultas::es_sin_entrega(sit) {
                    (if sit == "superseded" {
                        "superseded"
                    } else {
                        "descartado"
                    })
                    .to_string()
                } else {
                    let sesion = e.get("session").and_then(|v| v.as_str()).unwrap_or("");
                    if sesion.is_empty() || procesados.contains(sesion) {
                        "sin_entrega".to_string()
                    } else {
                        "encolado".to_string()
                    }
                }
            }
        };
        regs.push(EntradaCola {
            id,
            ticket: e.get("ticket").and_then(|v| v.as_str()).map(str::to_string),
            estado,
        });
    }
    (entradas, regs)
}

/// Stored projection state of `id` (`relay_log::proyeccion::leer`), the
/// one reader both launch paths ask: `None` without a base or a row.
pub(crate) fn estado_proyectado(root: &Path, id: &str) -> Option<relay_core::estado::Estado> {
    let base = relay_engine_base::receipt_base::base(root)?;
    let pid = relay_core::ids::PedidoId::nuevo(id).ok()?;
    relay_log::proyeccion::leer(&base, &pid)
        .ok()?
        .map(|p| p.estado().clone())
}

/// First of `ids` whose stored projection parks its ticket: `Escalated`
/// (awaiting the supervisor's `resolve`) or `Devuelto` with the motor's
/// rework already on its way. The receipt text never decides — a return
/// lands `superseded` there while the machine still waits. This is the
/// single place the launch paths (`encolar` and the `lanzables`
/// projection) ask; a `Devuelto` nobody relaunches does not hold its
/// ticket here.
pub(crate) fn pedido_bloqueado_en_proyeccion(root: &Path, ids: &[String]) -> Option<String> {
    let base = relay_engine_base::receipt_base::base(root);
    pedido_bloqueado_con_base(base.as_ref(), root, ids)
}

/// [`pedido_bloqueado_en_proyeccion`] over a base connection the caller
/// already opened: a gather asks it per candidate ticket and must not
/// reopen (and re-migrate-check) the store every time
/// (LANZAR-CPU-PERFIL).
pub(crate) fn pedido_bloqueado_con_base(
    base: Option<&rusqlite::Connection>,
    root: &Path,
    ids: &[String],
) -> Option<String> {
    let base = base?;
    for id in ids {
        let Ok(pid) = relay_core::ids::PedidoId::nuevo(id) else {
            continue;
        };
        let estado = relay_log::proyeccion::leer(&base, &pid)
            .ok()
            .flatten()
            .map(|p| p.estado().clone());
        match estado {
            Some(relay_core::estado::Estado::Escalated { .. }) => return Some(id.clone()),
            Some(relay_core::estado::Estado::Devuelto)
                if crate::rework::devuelto_con_rework_en_camino(root, id) =>
            {
                return Some(id.clone());
            }
            _ => {}
        }
    }
    None
}

/// Per-ticket indexes of one gather for [`pedido_para_ticket_idx`]:
/// queue entries and resolved records by ticket, the queue state by
/// request id and every id of a ticket in scan order. Built once per
/// gather instead of scanning the whole queue and log per candidate
/// ticket (LANZAR-CPU-PERFIL).
pub(crate) struct IndicesPedido<'a> {
    cola_por_ticket: BTreeMap<String, Vec<&'a relay_log::QueueEntry>>,
    estado_por_pid: BTreeMap<&'a str, &'a str>,
    registros_por_ticket: BTreeMap<String, Vec<&'a EntradaCola>>,
    ids_por_ticket: BTreeMap<String, Vec<String>>,
}

impl<'a> IndicesPedido<'a> {
    pub(crate) fn armar(
        cola: &'a [relay_log::QueueEntry],
        estados: &'a (Vec<EntradaCola>, Vec<EntradaCola>),
    ) -> Self {
        let mut cola_por_ticket: BTreeMap<String, Vec<&relay_log::QueueEntry>> = BTreeMap::new();
        for entrada in cola {
            if let Some(t) = entrada.data.get("ticket").and_then(|v| v.as_str()) {
                cola_por_ticket
                    .entry(t.to_string())
                    .or_default()
                    .push(entrada);
            }
        }
        let mut estado_por_pid: BTreeMap<&str, &str> = BTreeMap::new();
        let mut ids_por_ticket: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for e in &estados.0 {
            estado_por_pid
                .entry(e.id.as_str())
                .or_insert(e.estado.as_str());
            if let Some(t) = e.ticket.as_deref() {
                ids_por_ticket
                    .entry(t.to_string())
                    .or_default()
                    .push(e.id.clone());
            }
        }
        let mut registros_por_ticket: BTreeMap<String, Vec<&EntradaCola>> = BTreeMap::new();
        for e in &estados.1 {
            if let Some(t) = e.ticket.as_deref() {
                registros_por_ticket
                    .entry(t.to_string())
                    .or_default()
                    .push(e);
                ids_por_ticket
                    .entry(t.to_string())
                    .or_default()
                    .push(e.id.clone());
            }
        }
        Self {
            cola_por_ticket,
            estado_por_pid,
            registros_por_ticket,
            ids_por_ticket,
        }
    }
}

impl<'a> IndicesPedido<'a> {
    /// A live request without a delivery for `ticket` over the indexed
    /// log records: `entregas_ids` is the set of delivered request ids of
    /// the ticket, precomputed by the gather over every receipt once.
    pub(crate) fn en_vuelo(&self, ticket: &str, entregas_ids: &BTreeSet<String>) -> bool {
        self.registros_por_ticket
            .get(ticket)
            .is_some_and(|registros| {
                registros.iter().any(|e| {
                    !entregas_ids.contains(e.id.as_str())
                        && relay_engine_base::cola_lanzar::VIVOS.contains(&e.estado.as_str())
                })
            })
    }
}

/// First open request for a ticket over queue files then the log, over
/// the gather's [`IndicesPedido`] and its one base connection.
pub(crate) fn pedido_para_ticket_idx(
    root: &Path,
    base: Option<&rusqlite::Connection>,
    indices: &IndicesPedido,
    ticket: &str,
    esperando: &BTreeSet<String>,
) -> Option<String> {
    let sufijo = |estado: relay_core::estado::Estado| relay_log::proyectar_recibo::sufijo(&estado);
    let abiertos = [
        sufijo(relay_core::estado::Estado::Alta),
        sufijo(relay_core::estado::Estado::Trabajando),
        sufijo(relay_core::estado::Estado::Detenido),
    ];
    if let Some(entradas) = indices.cola_por_ticket.get(ticket) {
        for entrada in entradas {
            if !abiertos.contains(&entrada.suffix.as_str()) {
                continue;
            }
            let datos = &entrada.data;
            let pid = datos.get("id").and_then(|v| v.as_str()).map_or_else(
                || {
                    entrada
                        .name
                        .strip_suffix(&entrada.suffix)
                        .unwrap_or(&entrada.name)
                        .to_string()
                },
                str::to_string,
            );
            // An order queued behind its predecessor is not an open request of
            // the board: its real wait is the dependency (DEPENDIENTE-SE-LANZA-SOLO).
            if esperando.contains(&pid) {
                continue;
            }
            let estado = indices
                .estado_por_pid
                .get(pid.as_str())
                .copied()
                .unwrap_or("encolado");
            if relay_engine_base::cola_lanzar::abierto(estado, false) {
                return Some(pid);
            }
        }
    }
    if let Some(registros) = indices.registros_por_ticket.get(ticket) {
        for e in registros {
            if relay_engine_base::cola_lanzar::abierto(&e.estado, false) {
                return Some(e.id.clone());
            }
        }
    }
    // The receipt of a parked order reads terminal (`superseded`), so the
    // file-visible states above miss it: the stored projection decides.
    let ids: Vec<String> = indices
        .ids_por_ticket
        .get(ticket)
        .map(|ids| {
            ids.iter()
                .filter(|id| !esperando.contains(id.as_str()))
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    pedido_bloqueado_con_base(base, root, &ids)
}

/// Merged PR numbers from closed receipts.
pub(crate) fn prs_mergeadas(recibos: &BTreeMap<String, serde_json::Value>) -> BTreeSet<u64> {
    recibos
        .values()
        .filter(|d| d.get("status").and_then(|v| v.as_str()) == Some("closed"))
        .filter_map(|d| d.get("pr").and_then(serde_json::Value::as_u64))
        .collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::estado_de_recibo;

    /// `dev_worktree descartar` writes `discarded`; it must not stay open
    /// (fell through to `entregado` and held the machine quota).
    #[test]
    fn a_discarded_receipt_is_terminal() {
        for sit in ["discarded", "descartado", "dropped"] {
            let r = serde_json::json!({"id": "X", "status": sit});
            assert_eq!(estado_de_recibo(&r), "descartado", "{sit}");
        }
        let r = serde_json::json!({"id": "X", "status": "delivered"});
        assert_eq!(estado_de_recibo(&r), "entregado");
    }
}
