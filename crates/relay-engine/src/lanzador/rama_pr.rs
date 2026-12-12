//! `open_pr.reusar_rama` for the launcher (RUST-91A-LANZADOR L3): a retry
//! outside a line works on the branch of the ticket's open PR. The decision
//! is `relay_request::register_pr`; this module gathers its inputs (every
//! delivery receipt and the launch log's ticket per id).

use relay_request::register_pr::{debe_reusar, rama_de_recibos, Recibo};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;

/// Every delivery receipt, as the fields `rama_de_recibos` reads: the
/// single enumeration of `relay_log::show_deliveries` (table rows first,
/// live and archived files filling the gaps, one document per id), so no
/// reader walks `.lanzar/archivo` itself. Sorted by id.
#[must_use]
pub fn recibos(root: &Path) -> Vec<Recibo> {
    let base = relay_log::connect_if_present(&relay_log::ruta_db(root));
    relay_log::show_deliveries(base.as_ref(), root)
        .iter()
        .filter_map(|(id, d)| {
            let o = d.as_object()?;
            let s = |k: &str| o.get(k).and_then(Value::as_str);
            serde_json::from_value(json!({
                "id": id, "ticket": s("ticket"), "rama": s("branch"), "estado": s("status"),
                "pr": o.get("pr"), "pr_rama": s("pr_branch").or_else(|| s("pr_abierta_rama")),
                "pr_abierta": o.get("pr_abierta"), "pr_abierta_rama": s("pr_abierta_rama"),
            }))
            .ok()
        })
        .collect()
}

/// The entry's fields for a retry on its PR branch (`rama_pr`, `branch`,
/// `pr_retry`), or `None` when it keeps its own `dev/<id>`.
#[must_use]
pub fn reusar(root: &Path, entry: &Value) -> Option<Value> {
    let retry = entry.get("retry").and_then(Value::as_bool).unwrap_or(false);
    let linea = entry.get("linea").and_then(Value::as_str);
    if !debe_reusar(retry, linea) {
        return None;
    }
    let por_id: BTreeMap<String, String> = super::cuota::registros(root)
        .iter()
        .filter_map(|e| {
            Some((
                e.get("id")?.as_str()?.to_string(),
                e.get("ticket")?.as_str()?.to_string(),
            ))
        })
        .filter(|(i, t)| !i.is_empty() && !t.is_empty())
        .collect();
    let ticket = entry
        .get("ticket")
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .or_else(|| entry.get("id").and_then(Value::as_str))
        .unwrap_or("");
    let (rama, pr) = rama_de_recibos(&recibos(root), &por_id, ticket)?;
    Some(json!({"rama_pr": rama, "branch": rama, "pr_retry": pr}))
}
