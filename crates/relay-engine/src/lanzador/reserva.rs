//! Queue writes of the launcher (RUST-91A-LANZADOR): the claim of a request
//! and its refusal, from `launch.try_launch_one`. Every write of
//! `.lanzar/<id>.json*` goes through `relay-log`, the single writer, with
//! the payload `messaging.store._cuerpo_recibo` built.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use super::elegir::Candidato;
use crate::ops::titulo_op;

const SUFIJOS: [&str; 5] = [
    ".json.claim",
    ".json.blocked",
    ".json.discarded",
    ".json",
    ".delivery",
];

/// Writes `datos` as the queue file `ruta` of `inbox` through `relay-log`.
pub(crate) fn escribir(
    inbox: &Path,
    ruta: &Path,
    datos: &Value,
    cuando: &str,
) -> Result<Value, String> {
    let texto = ruta.display().to_string();
    let nombre = ruta
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let id = nombre
        .split(".json")
        .next()
        .unwrap_or("")
        .split(".delivery")
        .next()
        .unwrap_or("");
    let pid = relay_core::ids::PedidoId::nuevo(id).map_err(|e| e.to_string())?;
    let mut carga: Map<String, Value> = datos
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, _)| !k.starts_with('_'))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    carga.insert("id".into(), json!(id));
    let sufijo = SUFIJOS
        .iter()
        .find(|s| texto.ends_with(*s))
        .copied()
        .unwrap_or("");
    carga.insert("_sufijo".into(), json!(sufijo));
    carga.insert("_ruta".into(), json!(texto));
    let mut base = relay_log::conectar(&relay_log::ruta_db(inbox)).map_err(|e| e.to_string())?;
    // `origen` is UNIQUE in `eventos`: number every write.
    let n: i64 = base
        .query_row("SELECT COALESCE(MAX(id), 0) + 1 FROM eventos", [], |f| {
            f.get(0)
        })
        .unwrap_or(1);
    relay_log::proyectar_recibo(
        &mut base,
        inbox,
        &pid,
        &Value::Object(carga),
        cuando,
        "lanzador",
        &format!("lanzador/{id}#{n}"),
    )
    .map_err(|e| e.to_string())
}

/// Blocks `c` with `error`; `false` when it was already blocked with it (no write, no notice).
pub fn bloquear(
    inbox: &Path,
    c: &mut Candidato,
    error: &str,
    cuando: &str,
) -> Result<bool, String> {
    if c.campo("status") == Some("blocked") && c.campo("error") == Some(error) {
        return Ok(false);
    }
    if let Some(m) = c.datos.as_object_mut() {
        m.insert("status".into(), json!("blocked"));
        m.insert("error".into(), json!(error));
    }
    escribir(inbox, &c.ruta, &c.datos, cuando)?;
    Ok(true)
}

/// Claims `c` for the launcher `pid`: `launching`, one title per attempt,
/// phase `reservado`, and the file moves to `.json.claim`.
pub fn reclamar(
    inbox: &Path,
    c: &mut Candidato,
    pid: u32,
    cuando: &str,
) -> Result<PathBuf, String> {
    let titulo = titulo_op(&json!({
        "ticket": c.campo("ticket").unwrap_or(""),
        "id": c.campo("id").unwrap_or(""),
        "intentos": c.datos.get("intentos").and_then(Value::as_i64).unwrap_or(0),
    }))["titulo"]
        .clone();
    if let Some(m) = c.datos.as_object_mut() {
        m.insert("status".into(), json!("launching"));
        m.insert("launcher_pid".into(), json!(pid));
        m.insert("title".into(), titulo);
        m.insert("fase".into(), json!("reservado"));
    }
    escribir(inbox, &c.ruta, &c.datos, cuando)?;
    let reclamado = PathBuf::from(format!("{}.claim", c.ruta.display()));
    std::fs::rename(&c.ruta, &reclamado).map_err(|e| e.to_string())?;
    c.ruta.clone_from(&reclamado);
    Ok(reclamado)
}
