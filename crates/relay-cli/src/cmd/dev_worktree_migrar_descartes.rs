//! `relay dev_worktree migrar-descartes <root> [--seco]`: one-shot maintenance
//! migration: every `.json.discarded` queue record whose live receipt is still
//! non-terminal gets its terminal receipt in the same step through the shared
//! discard function, behind a verified backup. Scope is receipts only: no gate
//! rows, worktree or branch is touched. Already-terminal or missing receipts
//! are reported and skipped; a receipt carrying a delivery commit is skipped
//! for a human (a commit is delivery evidence, not a stub).

use crate::args::{flag_present, posicional};
use relay_core::json::texto;
use serde_json::Value;
use std::path::{Path, PathBuf};

pub const USO: &str = "uso: relay dev_worktree migrar-descartes <root> [--seco]";

/// Motive when the queue record carries none.
const MOTIVO_POR_DEFECTO: &str = "migración: pedido descartado con recibo activo";

/// Verified backup of `origen` under `respaldo_dir`: the copy is reread byte
/// for byte and a mismatch stops the receipt before any write.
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
    // The receipt comes from `relay_log::receipt_at` (table row first — a
    // prior migration terminalized it there, so a rerun must not migrate
    // twice — then the live file). `ruta` is only the backup input below.
    let ruta = relay_log::live_receipt_path(root, id);
    let Some(recibo) = relay_log::receipt_at(root, id) else {
        return serde_json::json!({
            "id": id,
            "estado": if ruta.is_file() { "omitido: recibo ilegible" } else { "omitido: sin recibo" }
        });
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
        relay_board::archivar::sello_respaldo(relay_core::entorno::epoch_now())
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
    // The discarded queue records enumerate in `relay-log`
    // (`discarded_queue_at`); this command only migrates.
    let mut filas: Vec<Value> = Vec::new();
    for (id, queue_motivo) in relay_log::discarded_queue_at(root) {
        filas.push(if relay_core::ids::PedidoId::nuevo(&id).is_err() {
            serde_json::json!({"id": id, "estado": "omitido: id inválido"})
        } else {
            migrar_uno(root, &id, &queue_motivo, seco)
        });
    }
    let migrados = filas
        .iter()
        .filter(|f| texto(f, "estado") == "migrado")
        .count();
    serde_json::json!({
        "migrados": migrados,
        "total": filas.len(),
        "seco": seco,
        "filas": filas,
    })
}

/// `args` start at `migrar-descartes`.
pub fn run(args: &[String]) -> i32 {
    let root = posicional(&args[1..], &["--motivo"]);
    let Some(root) = root else {
        eprintln!("{USO}");
        return 2;
    };
    let root = match relay_core::inbox::require_inbox(Path::new(&root)) {
        Ok(buzon) => buzon,
        Err(e) => {
            eprintln!("error: {e}");
            return 2;
        }
    };
    let seco = flag_present(args, "--seco");
    println!("{}", migrar(&root, seco));
    0
}
