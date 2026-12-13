//! Delivery receipts from the `recibos` table (FUENTE-UNICA-R1).
//!
//! Moved from relay-engine::proyeccion::recibos (RUST-66 3a/2); the engine
//! re-exports it. Readers take every id set and document from
//! `relay_log::consultas` / `relay_log::proyectar_recibo::mostrar_*`: no
//! `.lanzar` traversal and no SQL here (M-2537). Without an event DB the
//! table APIs answer from the files, so file-only fixtures keep working.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::path::Path;

/// The event DB when `root` has one: readers never create it.
pub(crate) fn base_si_hay(root: &Path) -> Option<rusqlite::Connection> {
    let db = relay_log::ruta_db(root);
    if !db.is_file() {
        return None;
    }
    relay_log::conectar(&db).ok()
}

/// Receipts by id: the table first, the files only for gap ids.
pub fn leer_recibos(root: &Path) -> BTreeMap<String, serde_json::Value> {
    let base = base_si_hay(root);
    let todos = relay_log::mostrar_todos(base.as_ref(), root).unwrap_or_default();
    let mut out = BTreeMap::new();
    for (id, mut datos) in todos {
        // 143 of 231 live receipts (2026-12-09) carry no `ticket`: every
        // reader matches by it, so a closed RUST-91A-LANZADOR still read
        // as an open predecessor. The id always starts with the ticket.
        if datos.get("ticket").and_then(|v| v.as_str()).is_none() {
            if let (Some(ticket), Some(mapa)) = (ticket_de_pedido(&id), datos.as_object_mut()) {
                mapa.insert("ticket".to_string(), serde_json::Value::String(ticket));
            }
        }
        out.insert(id, datos);
    }
    out
}

/// Ticket from a request id: the prefix before the first `--`, like
/// `board.auto_close.ticket_de_pedido`; `None` when it is not a ticket id.
#[must_use]
pub fn ticket_de_pedido(pid: &str) -> Option<String> {
    let prefijo = pid.split("--").next().unwrap_or("");
    let mut letras = prefijo.chars();
    if !letras.next().is_some_and(|c| c.is_ascii_alphanumeric())
        || !letras.all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
    {
        return None;
    }
    Some(prefijo.to_string())
}

/// Ids of the `delivered` receipts of PR `pr`, sorted (`records.pedidos_de_pr`).
///
/// With an event DB this is [`relay_log::consultas::pedidos_de_pr`]
/// straight from the table; without one, the same filter over the files.
#[must_use]
pub fn pedidos_de_pr(root: &Path, pr: u64) -> Vec<String> {
    if let Some(base) = base_si_hay(root) {
        let pr_i64 = i64::try_from(pr).unwrap_or(i64::MAX);
        return relay_log::pedidos_de_pr(&base, pr_i64).unwrap_or_default();
    }
    let mut ids: Vec<String> = relay_log::receipts_with_path_at(root)
        .into_iter()
        .filter(|(_, _, d)| {
            d.get("pr").and_then(serde_json::Value::as_u64) == Some(pr)
                && d.get("status").and_then(|s| s.as_str()) == Some("delivered")
        })
        .map(|(id, _, _)| id)
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

/// The head to merge of PR `pr`: the one `pr_head` of its delivered
/// receipts, `None` with none, an error when they disagree (`head_de_pr`).
pub fn head_registrado(root: &Path, pr: u64) -> Result<Option<String>, String> {
    let recibos = leer_recibos(root);
    let cabezas: Vec<Option<String>> = pedidos_de_pr(root, pr)
        .iter()
        .map(|id| {
            recibos
                .get(id)
                .and_then(|d| d.get("pr_head"))
                .and_then(|h| h.as_str())
                .filter(|h| !h.is_empty())
                .map(str::to_string)
        })
        .collect();
    crate::register_pr::validacion::head_de_pr(pr, &cabezas)
}

/// Every signature row of PR `pr`: the `Firmada` events plus the frozen
/// file rows, deduped ([`relay_log::firmas_todas`], FUENTE-UNICA-S6).
#[must_use]
pub fn firmas_de_pr(gestion: &Path, pr: u64) -> Vec<serde_json::Map<String, serde_json::Value>> {
    relay_log::firmas_todas(base_si_hay(&gestion.join("inbox")).as_ref(), gestion)
        .into_iter()
        .filter(|f| {
            f.get("pr")
                .and_then(|n| n.as_u64().or_else(|| n.as_i64().map(|i| i as u64)))
                == Some(pr)
        })
        .filter_map(|f| f.as_object().cloned())
        .collect()
}
