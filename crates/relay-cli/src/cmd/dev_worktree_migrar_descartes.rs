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
    let ruta = root.join(".lanzar").join(format!("{id}.delivery"));
    // FUENTE-UNICA-R4: the `recibos` row is the current receipt (a prior
    // migration terminalized it there; the legacy file still shows the old
    // status, so a rerun must not migrate twice). The legacy file remains
    // the source for never-projected receipts and the backup input below.
    let en_tabla = relay_log::connect_if_present(&relay_log::ruta_db(root)).and_then(|base| {
        let pid = relay_core::ids::PedidoId::nuevo(id).ok()?;
        relay_log::mostrar_recibo(&base, root, &pid).ok().flatten()
    });
    let recibo: Value = match en_tabla {
        Some(v) => v,
        None => match std::fs::read_to_string(&ruta) {
            Ok(crudo) => match serde_json::from_str(&crudo) {
                Ok(v) => v,
                Err(_) => {
                    return serde_json::json!({"id": id, "estado": "omitido: recibo ilegible"})
                }
            },
            Err(_) => return serde_json::json!({"id": id, "estado": "omitido: sin recibo"}),
        },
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
    let qdir = root.join(".lanzar");
    let mut nombres: Vec<String> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&qdir) {
        for e in rd.filter_map(|e| e.ok()) {
            let nombre = e.file_name().to_string_lossy().into_owned();
            if nombre.ends_with(".json.discarded") {
                nombres.push(nombre);
            }
        }
    }
    nombres.sort();
    let mut filas: Vec<Value> = Vec::new();
    for nombre in nombres {
        let id = nombre.trim_end_matches(".json.discarded").to_string();
        if relay_core::ids::PedidoId::nuevo(&id).is_err() {
            filas.push(serde_json::json!({"id": id, "estado": "omitido: id inválido"}));
            continue;
        }
        let queue_motivo = std::fs::read_to_string(qdir.join(&nombre))
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .map(|d| texto(&d, "motivo").to_string())
            .unwrap_or_default();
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
