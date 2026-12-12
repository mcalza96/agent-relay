//! Shared receipt reads for the engine (FUENTE-UNICA-R3/R6): the event base
//! when the inbox has one (readers never create it), and the single
//! table-first receipt reads through `relay_log::consultas` /
//! `mostrar_*`. Every engine reader that needs a receipt goes through here
//! so no module builds a `.lanzar/<id>.delivery` path or opens the base its
//! own way.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

/// The event base of `root` when its DB file already exists; `None` for a
/// fresh inbox (no file or no mailbox root), never creating anything.
pub(crate) fn base(root: &Path) -> Option<rusqlite::Connection> {
    relay_log::connect_if_present(&relay_log::ruta_db(root))
}

/// The receipt document of `id` through the single relay-log reader
/// (FUENTE-UNICA-S2 item 4b): the table row when the inbox has a base,
/// the live file only while there is no base file yet. `None` when the
/// id is not a pedido id or the answering source holds nothing.
pub(crate) fn show(root: &Path, id: &str) -> Option<Value> {
    relay_log::receipt_at(root, id)
}

/// The ticket-default graft `relay-request` applied over `mostrar_*`: every
/// reader matches by `ticket`, and many receipts carry none (the id always
/// starts with it). Pure over the id, so the migrated enumerations below
/// answer exactly what `leer_recibos`/`recibos_con_ruta` answered.
fn injertar_ticket(id: &str, datos: &mut Value) {
    if datos.get("ticket").and_then(Value::as_str).is_none() {
        if let (Some(ticket), Some(mapa)) = (
            relay_request::recibos::ticket_de_pedido(id),
            datos.as_object_mut(),
        ) {
            mapa.insert("ticket".to_string(), Value::String(ticket));
        }
    }
}

/// Every receipt document by id: `mostrar_todos` (table rows plus file gaps
/// inside relay-log) with the ticket graft. Same answer the file walk gave
/// through `relay-request::recibos::leer_recibos`.
pub(crate) fn todos(root: &Path) -> BTreeMap<String, Value> {
    let base = base(root);
    let mut out = BTreeMap::new();
    for (id, mut datos) in relay_log::mostrar_todos(base.as_ref(), root).unwrap_or_default() {
        injertar_ticket(&id, &mut datos);
        out.insert(id, datos);
    }
    out
}

/// Every receipt document by id, failing when the event base cannot be read.
///
/// [`todos`] swallows the error into an empty map, which a reader that
/// *acts* on absence (the orphan sweep) must never see: an occupied or
/// unreadable base would make every worktree look receipt-less. When the
/// DB file exists it must open and answer; only a fresh inbox without one
/// falls back to the file enumeration. Callers that retire worktrees on
/// this answer use this and retire nothing on `Err`.
pub(crate) fn todos_legible(root: &Path) -> Result<BTreeMap<String, Value>, String> {
    let ruta = relay_log::ruta_db(root);
    let base = if ruta.is_file() {
        Some(
            relay_log::conectar(&ruta)
                .map_err(|e| format!("event base {} unreadable: {e}", ruta.display()))?,
        )
    } else {
        None
    };
    let mut out = BTreeMap::new();
    for (id, mut datos) in
        relay_log::mostrar_todos(base.as_ref(), root).map_err(|e| e.to_string())?
    {
        injertar_ticket(&id, &mut datos);
        out.insert(id, datos);
    }
    Ok(out)
}

/// Every receipt with its path (`relay_log::receipts_with_paths`, sorted
/// by path), ticket graft included: the enumeration the nota/reconcile
/// readers consume verbatim.
pub(crate) fn con_ruta(root: &Path) -> Vec<(String, PathBuf, Value)> {
    let base = base(root);
    relay_log::receipts_with_paths(base.as_ref(), root)
        .unwrap_or_default()
        .into_iter()
        .map(|(id, ruta, mut datos)| {
            injertar_ticket(&id, &mut datos);
            (id, ruta, datos)
        })
        .collect()
}

/// Every `.delivery` document by id, verbatim (no ticket graft): the table
/// `.delivery` rows plus the legacy files that fill the gaps, deduplicated
/// by id with the row winning, sorted by id. Readers that need the delivery
/// enumeration (not the whole receipt map) come through here instead of
/// calling `relay_log::show_deliveries` themselves.
pub(crate) fn deliveries(root: &Path) -> Vec<(String, Value)> {
    let base = base(root);
    relay_log::show_deliveries(base.as_ref(), root)
}

/// Ids of the `delivered` receipts of PR `pr`, sorted: the table query
/// (`consultas::pedidos_de_pr`) when the inbox has a base, the same filter
/// over the relay-log file enumeration (`mostrar_todos`) without one.
pub(crate) fn pedidos_de_pr(root: &Path, pr: u64) -> Vec<String> {
    if let Some(base) = base(root) {
        let pr_i64 = i64::try_from(pr).unwrap_or(i64::MAX);
        return relay_log::consultas::pedidos_de_pr(&base, pr_i64).unwrap_or_default();
    }
    relay_log::mostrar_todos(None, root)
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, d)| {
            d.get("pr").and_then(Value::as_u64) == Some(pr)
                && d.get("status").and_then(Value::as_str) == Some("delivered")
        })
        .map(|(id, _)| id)
        .collect()
}

/// Documents of `ids` through the single relay-log reader (one
/// semantic, FUENTE-UNICA-S2 item 4b). Ids that are not pedido ids map
/// to `None` (table keys are pedido ids by construction).
pub(crate) fn docs_de(root: &Path, ids: &[String]) -> BTreeMap<String, Option<Value>> {
    ids.iter()
        .map(|id| (id.clone(), relay_log::receipt_at(root, id)))
        .collect()
}

/// The head to merge of PR `pr`: the one `pr_head` of its delivered receipts
/// (read with `mostrar_recibos`), `None` with none, an error when they
/// disagree.
pub(crate) fn head_registrado(root: &Path, pr: u64) -> Result<Option<String>, String> {
    let ids = pedidos_de_pr(root, pr);
    let docs = docs_de(root, &ids);
    let cabezas: Vec<Option<String>> = ids
        .iter()
        .map(|id| {
            docs.get(id)
                .cloned()
                .flatten()
                .and_then(|d| d.get("pr_head").cloned())
                .and_then(|h| h.as_str().filter(|h| !h.is_empty()).map(str::to_string))
        })
        .collect();
    relay_request::register_pr::validacion::head_de_pr(pr, &cabezas)
}

/// The `status` of the table row of `id`, if the base has one (the presence
/// vote the presign gate reads instead of the live file).
pub(crate) fn estado_fila(root: &Path, id: &str) -> Option<String> {
    relay_log::consultas::estado_fila(&base(root)?, id)
}

/// CONS-MAQUINA R2: a legacy receipt (file or row) with no stored
/// projection is seeded as history through the importer before a live
/// write stamps or moves it — the live write itself lands at most one
/// typed transition and never walks a legacy order to its state. No-op
/// when a projection already exists.
pub(crate) fn sembrar_si_sin_proyeccion(
    base: &mut rusqlite::Connection,
    root: &Path,
    id: &relay_core::ids::PedidoId,
    doc: &Value,
    cuando: &str,
    actor: &str,
    origen: &str,
) -> Result<(), String> {
    if matches!(relay_log::proyeccion::leer(base, id), Ok(None)) {
        relay_log::importar_recibo(base, root, id, doc, cuando, actor, origen)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}
