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

/// Receipts with their file: `(id, path, data)`, sorted by path.
///
/// Same walk as [`leer_recibos`] (`_rutas_recibos` in `store.py`); the id
/// falls back to the file stem when the receipt carries none.
pub fn recibos_con_ruta(root: &Path) -> Vec<(String, PathBuf, serde_json::Value)> {
    let mut out = Vec::new();
    for ruta in rutas_recibos(root) {
        let datos: serde_json::Value = match std::fs::read_to_string(&ruta)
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
