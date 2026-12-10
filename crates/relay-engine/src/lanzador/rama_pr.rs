//! `open_pr.reusar_rama` for the launcher (RUST-91A-LANZADOR L3): a retry
//! outside a line works on the branch of the ticket's open PR. The decision
//! is `relay_request::register_pr`; this module gathers its inputs (every
//! receipt, live and archived, and the launch log's ticket per id).

use relay_request::register_pr::{debe_reusar, rama_de_recibos, Recibo};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

fn deliveries(dir: &Path, out: &mut Vec<PathBuf>, hondo: bool) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() && hondo {
            deliveries(&p, out, true);
        } else if p.extension().is_some_and(|x| x == "delivery") {
            out.push(p);
        }
    }
}

/// `records.recibos`: every readable receipt, sorted by path, as the
/// fields `rama_de_recibos` reads.
///
/// The event base votes first: rows without a file (native receipts, pruned
/// files) join the walk. Files keep their order and win every tie, so with
/// the single writer the result matches the file walk exactly.
#[must_use]
pub fn recibos(root: &Path) -> Vec<Recibo> {
    let vivos = root.join(".lanzar");
    let mut rutas = Vec::new();
    deliveries(&vivos, &mut rutas, false);
    deliveries(&vivos.join("archivo"), &mut rutas, true);
    rutas.sort();
    rutas.dedup();
    let mut vistos = BTreeSet::new();
    let mut salida: Vec<Recibo> = rutas
        .iter()
        .filter_map(|p| {
            let d: Value = serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()?;
            let id = d.get("id").and_then(Value::as_str).map_or_else(
                || {
                    p.file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_string()
                },
                str::to_string,
            );
            vistos.insert(id.clone());
            a_recibo(&id, &d)
        })
        .collect();
    if let Some(base) = crate::recibos_base::abrir(root) {
        if let Ok(filas) = relay_log::deliveries(&base) {
            let mut resto: Vec<Recibo> = filas
                .iter()
                .filter(|(id, _)| !vistos.contains(id))
                .filter_map(|(id, d)| a_recibo(id, d))
                .collect();
            resto.sort_by(|a, b| a.id.cmp(&b.id));
            salida.extend(resto);
        }
    }
    salida
}

/// The `rama_de_recibos` view of one receipt JSON.
fn a_recibo(id: &str, d: &Value) -> Option<Recibo> {
    let o = d.as_object()?;
    let s = |k: &str| o.get(k).and_then(Value::as_str);
    serde_json::from_value(json!({
        "id": id, "ticket": s("ticket"), "rama": s("branch"), "estado": s("status"),
        "pr": o.get("pr"), "pr_rama": s("pr_branch").or_else(|| s("pr_abierta_rama")),
        "pr_abierta": o.get("pr_abierta"), "pr_abierta_rama": s("pr_abierta_rama"),
    }))
    .ok()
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
