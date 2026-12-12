//! Launch queue, log records and delivery receipts with their states.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::cola_lanzar::EntradaCola;

use super::tickets::es_sin_entrega;

/// Raw queue entries come from `relay_log::queue_at` (FUENTE-UNICA-S2
/// item 4c deleted the `leer_cola` wrapper here): table queue rows
/// unioned with the live files by id, inside `relay-log`.
/// Launch log records (`inbox/.lanzar/log`, one JSON per line).
pub fn leer_registro(root: &Path) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    let texto = match std::fs::read_to_string(root.join(".lanzar").join("log")) {
        Ok(t) => t,
        Err(_) => return out,
    };
    for linea in texto.lines() {
        if linea.trim().is_empty() {
            continue;
        }
        if let Ok(serde_json::Value::Object(_)) = serde_json::from_str::<serde_json::Value>(linea) {
            out.push(serde_json::from_str(linea).unwrap_or(serde_json::Value::Null));
        }
    }
    out
}

// RUST-66 (3a/2): the receipt walk lives in relay-request::recibos so the
// request layer (lines, close) reads receipts without the engine.
pub use relay_request::recibos::leer_recibos;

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
        if recibo
            .get("linea_integrada")
            .and_then(|v| v.as_bool().or_else(|| v.as_str().map(|s| !s.is_empty())))
            .unwrap_or(false)
        {
            return "integrado".to_string();
        }
        return "registrado".to_string();
    }
    "entregado".to_string()
}

/// Sessions the reap already processed (`.aviso-dev`, one id per line).
pub fn devs_procesados(root: &Path) -> BTreeSet<String> {
    match std::fs::read_to_string(root.join(".lanzar").join(".aviso-dev")) {
        Ok(t) => t
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect(),
        Err(_) => BTreeSet::new(),
    }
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
                } else if es_sin_entrega(sit) {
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

/// Open requests per open line (the `pedidos_vivos_por_linea` union, file side).
pub(crate) fn pedidos_vivos(
    registros: &[serde_json::Value],
    estados: &(Vec<EntradaCola>, Vec<EntradaCola>),
) -> BTreeMap<String, Vec<serde_json::Value>> {
    let por_id: BTreeMap<&str, &str> = estados
        .1
        .iter()
        .map(|e| (e.id.as_str(), e.estado.as_str()))
        .collect();
    let mut por_linea: BTreeMap<String, Vec<serde_json::Value>> = BTreeMap::new();
    for e in registros {
        let linea = e.get("linea").and_then(|v| v.as_str()).unwrap_or("");
        if linea.is_empty() {
            continue;
        }
        let id = e.get("id").and_then(|v| v.as_str()).unwrap_or("");
        let estado = por_id.get(id).copied().unwrap_or("encolado");
        if crate::cola_lanzar::TERMINALES.contains(&relay_log::consultas::normalizar(estado)) {
            continue;
        }
        if crate::cola_lanzar::abierto(estado, false) {
            por_linea
                .entry(linea.to_string())
                .or_default()
                .push(e.clone());
        }
    }
    por_linea
}

/// Live requests of each line, the rule `lanzables` projects: launch log ×
/// line, terminal states out. `resueltos` (id -> motor state) carries what a
/// harness already observed; without it `lanzado` stays open (fail-closed).
#[must_use]
pub fn vivos_por_linea(
    root: &Path,
    resueltos: Option<&BTreeMap<String, String>>,
) -> BTreeMap<String, Vec<serde_json::Value>> {
    let recibos = leer_recibos(root);
    let cola = relay_log::queue_at(root);
    let registros = leer_registro(root);
    let estados = estados_cola(root, &cola, &registros, &recibos, resueltos);
    pedidos_vivos(&registros, &estados)
}

/// First open request for a ticket over queue files then the log.
pub(crate) fn pedido_para_ticket(
    cola: &[relay_log::QueueEntry],
    estados: &(Vec<EntradaCola>, Vec<EntradaCola>),
    ticket: &str,
) -> Option<String> {
    let sufijo = |estado: relay_core::estado::Estado| relay_log::proyectar_recibo::sufijo(&estado);
    let abiertos = [
        sufijo(relay_core::estado::Estado::Alta),
        sufijo(relay_core::estado::Estado::Trabajando),
        sufijo(relay_core::estado::Estado::Detenido),
    ];
    for entrada in cola {
        if !abiertos.contains(&entrada.suffix.as_str()) {
            continue;
        }
        let datos = &entrada.data;
        if datos.get("ticket").and_then(|v| v.as_str()) != Some(ticket) {
            continue;
        }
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
        let estado = estados
            .0
            .iter()
            .find(|e| e.id == pid)
            .map_or("encolado", |e| e.estado.as_str());
        if crate::cola_lanzar::abierto(estado, false) {
            return Some(pid);
        }
    }
    crate::cola_lanzar::pedido_abierto(&[], &estados.1, ticket, false)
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
