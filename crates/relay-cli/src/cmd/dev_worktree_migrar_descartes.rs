//! `relay dev_worktree migrar-descartes <root> [--seco]`: one-shot maintenance
//! migration (DESCARTE-CIERRA-RECIBO): every `.json.discarded` queue record
//! whose live receipt is still non-terminal gets its terminal receipt in the
//! same step through the shared discard function, behind a verified backup.
//!
//! Scope is receipts only: no gate rows are touched, no worktree or branch
//! is retired. Already-terminal or missing receipts are reported and
//! skipped; a receipt carrying a delivery commit is skipped for a human (a
//! commit is delivery evidence, not a stub).

use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

/// Motive when the queue record carries none.
const MOTIVO_POR_DEFECTO: &str = "migración: pedido descartado con recibo activo";

fn texto<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

fn ahora_epoch() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// Verified backup of `origen` under `respaldo_dir` (the `archivar_cola`
/// pattern): the copy is reread byte for byte and a mismatch stops the
/// receipt before any write.
fn respaldar(origen: &Path, respaldo_dir: &Path) -> Result<PathBuf, String> {
    let nombre = origen
        .file_name()
        .ok_or_else(|| format!("sin nombre: {}", origen.display()))?;
    let destino = respaldo_dir.join(nombre);
    let crudo = std::fs::read(origen).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(respaldo_dir).map_err(|e| e.to_string())?;
    std::fs::write(&destino, &crudo).map_err(|e| e.to_string())?;
    let releido = std::fs::read(&destino).map_err(|e| e.to_string())?;
    if releido != crudo {
        return Err(format!(
            "el respaldo no calza; no se toca {}",
            origen.display()
        ));
    }
    Ok(destino)
}

/// Migrates one queue-discarded request; returns the outcome row.
fn migrar_uno(root: &Path, id: &str, queue_motivo: &str, seco: bool) -> Value {
    // FUENTE-UNICA-S2 item 4c: the receipt comes from the single
    // `relay_log::receipt_at` reader (table row first — a prior migration
    // terminalized it there, so a rerun must not migrate twice — then the
    // live legacy file for never-projected receipts). The path is only
    // the backup input below, built by relay-log.
    let ruta = relay_log::live_receipt_path(root, id);
    let recibo: Value = match relay_log::receipt_at(root, id) {
        Some(v) => v,
        None => {
            return serde_json::json!({
                "id": id,
                "estado": if ruta.is_file() {
                    "omitido: recibo ilegible"
                } else {
                    "omitido: sin recibo"
                }
            })
        }
    };
    if relay_log::consultas::es_final(texto(&recibo, "status")) {
        return serde_json::json!({"id": id, "estado": "omitido: recibo terminal"});
    }
    if !texto(&recibo, "commit").is_empty() {
        return serde_json::json!({"id": id, "estado": "omitido: con commit, revisión humana"});
    }
    let motivo = if queue_motivo.trim().is_empty() {
        MOTIVO_POR_DEFECTO
    } else {
        queue_motivo
    };
    if seco {
        return serde_json::json!({"id": id, "estado": "pendiente", "motivo": motivo});
    }
    let respaldo_dir = root.join(".lanzar").join("archivo").join(format!(
        "respaldo-descartes-{}",
        relay_board::archivar::sello_respaldo(ahora_epoch())
    ));
    if let Err(e) = respaldar(&ruta, &respaldo_dir) {
        return serde_json::json!({"id": id, "estado": format!("omitido: {e}")});
    }
    match crate::dev_worktree_descartar::terminalizar_recibo(root, id, motivo) {
        Ok(()) => serde_json::json!({"id": id, "estado": "migrado", "motivo": motivo,
            "respaldo": respaldo_dir.display().to_string()}),
        Err(e) => serde_json::json!({"id": id, "estado": format!("omitido: {e}")}),
    }
}

/// Migrates every queue-discarded request with a live receipt under `root`.
pub fn migrar(root: &Path, seco: bool) -> Value {
    // FUENTE-UNICA-S2 item 4c: the discarded queue records enumerate in
    // `relay-log` (`discarded_queue_at`); this command only migrates.
    let mut filas: Vec<Value> = Vec::new();
    for (id, queue_motivo) in relay_log::discarded_queue_at(root) {
        if relay_core::ids::PedidoId::nuevo(&id).is_err() {
            filas.push(serde_json::json!({"id": id, "estado": "omitido: id inválido"}));
            continue;
        }
        filas.push(migrar_uno(root, &id, &queue_motivo, seco));
    }
    let migrados = filas
        .iter()
        .filter(|f| texto(f, "estado") == "migrado")
        .count();
    let mut resumen = Map::new();
    resumen.insert("migrados".into(), migrados.into());
    resumen.insert("total".into(), filas.len().into());
    resumen.insert("seco".into(), seco.into());
    resumen.insert("filas".into(), Value::Array(filas));
    Value::Object(resumen)
}

/// `args` start at `migrar-descartes`.
pub fn run(args: &[String]) -> i32 {
    let root = args
        .iter()
        .enumerate()
        .skip(1)
        .find_map(|(i, a)| (!a.starts_with("--") && args[i - 1] != "--motivo").then_some(a));
    let Some(root) = root else {
        eprintln!("uso: relay dev_worktree migrar-descartes <root> [--seco]");
        return 2;
    };
    let root = std::path::absolute(root).unwrap_or_else(|_| PathBuf::from(root));
    let seco = args.iter().any(|a| a == "--seco");
    println!("{}", migrar(&root, seco));
    0
}
