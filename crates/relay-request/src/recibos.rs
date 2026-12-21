//! Delivery receipts from the `recibos` table (FUENTE-UNICA-R1).
//!
//! Moved from relay-engine::proyeccion::recibos (RUST-66 3a/2); the engine
//! re-exports it. Readers take every id set and document from
//! `relay_log::consultas` / `relay_log::proyectar_recibo::mostrar_*`: no
//! `.lanzar` traversal and no SQL here (M-2537). Without an event DB the
//! table APIs answer from the files, so file-only fixtures keep working.

#![forbid(unsafe_code)]

use std::path::Path;

/// The event DB when `root` has one: readers never create it.
pub(crate) fn base_si_hay(root: &Path) -> Option<rusqlite::Connection> {
    let db = relay_log::ruta_db(root);
    if !db.is_file() {
        return None;
    }
    relay_log::conectar(&db).ok()
}

/// Whether a receipt carries a PR: a missing `pr` key and an explicit
/// `"pr": null` both mean none (RECIBO-TIENE-PR).
#[must_use]
pub fn tiene_pr(datos: &serde_json::Value) -> bool {
    matches!(datos.get("pr"), Some(pr) if !pr.is_null())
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

/// The head to merge of PR `pr`: the one current head
/// ([`relay_log::head_vigente`], the last `PrAbierta`) of its delivered
/// requests, `None` with none, an error when they disagree (`head_de_pr`).
/// Without an event DB no request has a head (RONDA-POR-HEAD: one reader).
pub fn head_registrado(root: &Path, pr: u64) -> Result<Option<String>, String> {
    let cabezas: Vec<Option<String>> = pedidos_de_pr(root, pr)
        .iter()
        .map(|id| relay_log::head_vigente_at(root, id))
        .collect();
    crate::register_pr::validacion::head_de_pr(pr, &cabezas)
}

/// Every signature row of PR `pr`: the signature `Approved` events (and legacy `Firmada`) plus the frozen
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
