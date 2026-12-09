//! Delivery receipts: live `.lanzar/*.delivery` plus `.lanzar/archivo/**`.
//!
//! Moved from relay-engine::proyeccion::recibos (RUST-66 3a/2); the engine
//! re-exports it.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Receipts by id: live `*.delivery` plus `archivo/**`.
pub fn leer_recibos(root: &Path) -> BTreeMap<String, serde_json::Value> {
    let mut out = BTreeMap::new();
    for (id, _, datos) in recibos_con_ruta(root) {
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

/// Receipts with their file: `(id, path, data)`, sorted by path.
///
/// Same walk as [`leer_recibos`] (`_rutas_recibos` in `store.py`); the id
/// falls back to the file stem when the receipt carries none.
/// A receipt without `ticket` gets it from its id.
pub fn recibos_con_ruta(root: &Path) -> Vec<(String, PathBuf, serde_json::Value)> {
    let mut out = Vec::new();
    for ruta in rutas_recibos(root) {
        let mut datos: serde_json::Value = match std::fs::read_to_string(&ruta)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
        {
            Some(v) => v,
            None => continue,
        };
        let id = datos.get("id").and_then(|v| v.as_str()).map_or_else(
            || {
                ruta.file_stem()
                    .map_or(String::new(), |n| n.to_string_lossy().into_owned())
            },
            str::to_string,
        );
        // 143 of 231 live receipts (2026-12-09) carry no `ticket`: every
        // reader matches by it, so a closed RUST-91A-LANZADOR still read
        // as an open predecessor. The id always starts with the ticket.
        if datos.get("ticket").and_then(|v| v.as_str()).is_none() {
            if let (Some(t), Some(m)) = (ticket_de_pedido(&id), datos.as_object_mut()) {
                m.insert("ticket".into(), serde_json::Value::String(t));
            }
        }
        out.push((id, ruta, datos));
    }
    out
}

/// Live `*.delivery` plus `archivo/**`, sorted and deduplicated.
fn rutas_recibos(root: &Path) -> Vec<PathBuf> {
    let dir = root.join(".lanzar");
    let mut rutas = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.filter_map(|e| e.ok()) {
            if e.file_name().to_string_lossy().ends_with(".delivery") {
                rutas.push(e.path());
            }
        }
    }
    let mut pila = vec![dir.join("archivo")];
    while let Some(d) = pila.pop() {
        if let Ok(rd) = std::fs::read_dir(&d) {
            for e in rd.filter_map(|e| e.ok()) {
                let p = e.path();
                if p.is_dir() {
                    pila.push(p);
                } else if p.extension().is_some_and(|x| x == "delivery") {
                    rutas.push(p);
                }
            }
        }
    }
    rutas.sort();
    rutas.dedup();
    rutas
}

/// Ids of the `delivered` receipts of PR `pr`, sorted (`records.pedidos_de_pr`).
#[must_use]
pub fn pedidos_de_pr(root: &Path, pr: u64) -> Vec<String> {
    let mut ids: Vec<String> = recibos_con_ruta(root)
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

/// Every signature row of PR `pr` in `<gestion>/.sesiones/aprobaciones.jsonl`.
#[must_use]
pub fn firmas_de_pr(gestion: &Path, pr: u64) -> Vec<serde_json::Map<String, serde_json::Value>> {
    std::fs::read_to_string(gestion.join(".sesiones").join("aprobaciones.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(l).ok())
        .filter(|f| f.get("pr").and_then(serde_json::Value::as_u64) == Some(pr))
        .collect()
}
