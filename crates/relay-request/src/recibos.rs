//! Delivery receipts: live `.lanzar/*.delivery` plus `.lanzar/archivo/**`.
//!
//! Moved from relay-engine::proyeccion::recibos (RUST-66 3a/2); the engine
//! re-exports it.
//!
//! Single source (FUENTE-UNICA-R1): id enumeration unions the file walk with
//! the `recibos` table, and every payload goes through the single reader
//! (`recibo_escritor::leer_recibo`, file first then the table). The table
//! alone cannot enumerate: the importer only reads the live `.lanzar`, never
//! `archivo/`, so archived-only receipts still come from the walk.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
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
/// Same id set as [`leer_recibos`] (file walk plus the `recibos` table);
/// every payload reads through the single reader
/// (`crate::recibo_escritor::leer_recibo`: live file first, then the table,
/// so a retry without a projected file still answers). The path is the live
/// file when present, the archived one when only archived, and the canonical
/// `ruta_recibo` for table-only rows.
/// A receipt without `ticket` gets it from its id.
pub fn recibos_con_ruta(root: &Path) -> Vec<(String, PathBuf, serde_json::Value)> {
    use crate::recibo_escritor::{leer_recibo, ruta_recibo};
    let rutas = rutas_recibos(root);
    // First path per file name wins; the walk sorts live `.lanzar/<name>`
    // before `.lanzar/archivo/...`, so live wins over archived.
    let mut por_nombre: BTreeMap<String, PathBuf> = BTreeMap::new();
    for ruta in &rutas {
        if let Some(nombre) = ruta.file_name().and_then(|n| n.to_str()) {
            por_nombre
                .entry(nombre.to_string())
                .or_insert_with(|| ruta.clone());
        }
    }
    let mut ids: BTreeSet<String> = BTreeSet::new();
    for ruta in &rutas {
        if let Some(id) = id_de_ruta(ruta) {
            ids.insert(id);
        }
    }
    // Table-only rows (projected, file pruned): the walk never sees them.
    // Read-only: never creates a missing database.
    let db_path = relay_log::ruta_db(root);
    if db_path.is_file() {
        if let Ok(base) = relay_log::conectar(&db_path) {
            if let Ok(mut stmt) = base.prepare("SELECT id FROM recibos") {
                if let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(0)) {
                    for row in rows.flatten() {
                        ids.insert(row);
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    for id in ids {
        let Some(datos) = leer_recibo(root, &id) else {
            continue;
        };
        let mut datos = datos;
        // 143 of 231 live receipts (2026-12-09) carry no `ticket`: every
        // reader matches by it, so a closed RUST-91A-LANZADOR still read
        // as an open predecessor. The id always starts with the ticket.
        if datos.get("ticket").and_then(|v| v.as_str()).is_none() {
            if let (Some(t), Some(m)) = (ticket_de_pedido(&id), datos.as_object_mut()) {
                m.insert("ticket".into(), serde_json::Value::String(t));
            }
        }
        let ruta = ruta_viva_o_archivo(root, &id, &por_nombre);
        // Canonical path for table-only rows (no file on disk).
        let ruta = match ruta {
            Some(p) => p,
            None => match relay_core::ids::PedidoId::nuevo(&id) {
                Ok(pid) => ruta_recibo(root, &pid),
                Err(_) => root.join(".lanzar").join(format!("{id}.delivery")),
            },
        };
        out.push((id, ruta, datos));
    }
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

/// Receipt id of a `.delivery` path: the `id` field wins, else the stem.
fn id_de_ruta(ruta: &Path) -> Option<String> {
    let texto = std::fs::read_to_string(ruta).ok()?;
    let datos: serde_json::Value = serde_json::from_str(&texto).ok()?;
    if let Some(id) = datos.get("id").and_then(|v| v.as_str()) {
        return Some(id.to_string());
    }
    ruta.file_stem().map(|n| n.to_string_lossy().into_owned())
}

/// Live file when present, else the archived one seen in the walk.
fn ruta_viva_o_archivo(
    root: &Path,
    id: &str,
    por_nombre: &BTreeMap<String, PathBuf>,
) -> Option<PathBuf> {
    let viva = root.join(".lanzar").join(format!("{id}.delivery"));
    if viva.is_file() {
        return Some(viva);
    }
    por_nombre.get(&format!("{id}.delivery")).cloned()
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
///
/// Single source: `consultas::pedidos_de_pr` on the table first, union the
/// file walk (archived-only receipts never reach the table, and a live file
/// may predate its import). Without a database the walk answers alone.
#[must_use]
pub fn pedidos_de_pr(root: &Path, pr: u64) -> Vec<String> {
    let mut ids = BTreeSet::new();
    let want: i64 = pr.min(i64::MAX as u64) as i64;
    let db_path = relay_log::ruta_db(root);
    if db_path.is_file() {
        if let Ok(base) = relay_log::conectar(&db_path) {
            if let Ok(filas) = relay_log::consultas::pedidos_de_pr(&base, want) {
                ids.extend(filas);
            }
        }
    }
    ids.extend(
        recibos_con_ruta(root)
            .into_iter()
            .filter(|(_, _, d)| {
                d.get("pr").and_then(serde_json::Value::as_u64) == Some(pr)
                    && d.get("status").and_then(|s| s.as_str()) == Some("delivered")
            })
            .map(|(id, _, _)| id),
    );
    ids.into_iter().collect()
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
