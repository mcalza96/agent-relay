//! A retry works on the branch of the ticket's open PR. The
//! decision is in `relay_request::register_pr`; this module gathers its
//! inputs (every delivery receipt and the launch log's ticket per id).

use relay_request::register_pr::{rama_de_recibos, Recibo};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;

/// The entry's fields for a retry on its PR branch (`rama_pr`, `branch`,
/// `pr_retry`), or `None` when it keeps its own `dev/<id>`.
#[must_use]
pub fn reusar(root: &Path, entry: &Value) -> Option<Value> {
    if !entry.get("retry").and_then(Value::as_bool).unwrap_or(false) {
        return None;
    }
    let por_id: BTreeMap<String, String> = relay_log::launches_at(root)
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
    // Every delivery receipt as the fields `rama_de_recibos` reads, through
    // the single delivery enumeration (sorted by id). A requeued order's
    // receipt may carry neither `pr` nor `pr_branch` (or be gone from the
    // delivery enumeration): the projection fills the gap through the
    // single `fill_pr_from_projection` reader.
    let mut recibos: Vec<Recibo> = crate::receipt_base::deliveries(root)
        .into_iter()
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
        .collect();
    relay_request::recibos::fill_pr_from_projection(root, ticket, &mut recibos);
    let (rama, pr) = rama_de_recibos(&recibos, &por_id, ticket)?;
    Some(json!({"rama_pr": rama, "branch": rama, "pr_retry": pr}))
}
