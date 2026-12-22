//! Quota marks for the wake nucleus.
//!
//! Decisions are pure over caller-supplied evidence; the caller keeps the
//! locks, the file writes and the signals.

#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde_json::{json, Value};

/// Quota mark file prefix (`<buzon>/.cuota-<harness>`).
pub const CUOTA_PREFIJO: &str = ".cuota-";

/// The pause in force: `inbox/.pausa` = `<owner PM> <ticket> [why]`; the owner is `None` unless it starts with `PM`.
pub fn pausa(root: &Path) -> Option<Option<String>> {
    let texto = std::fs::read_to_string(root.join(".pausa")).ok()?;
    let primera = texto.lines().next().unwrap_or("");
    Some(
        primera
            .split_whitespace()
            .next()
            .filter(|w| w.starts_with("PM"))
            .map(str::to_string),
    )
}

/// Harness names with a quota mark in `root`.
pub fn marcas(root: &Path) -> Vec<String> {
    let Ok(dir) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut out: Vec<String> = dir
        .filter_map(Result::ok)
        .filter_map(|e| {
            e.file_name()
                .to_str()?
                .strip_prefix(CUOTA_PREFIJO)
                .map(str::to_string)
        })
        .collect();
    out.sort();
    out
}

/// The mark path for a harness; `None` on a bad harness name.
#[must_use]
pub fn ruta_cuota(root: &Path, harness: &str) -> Option<std::path::PathBuf> {
    if harness.is_empty()
        || !harness
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return None;
    }
    Some(root.join(format!("{CUOTA_PREFIJO}{harness}")))
}

/// Decision for `atender_cuota`: create the mark once per episode, or skip.
///
/// `marca` is the current mark file content (`None` when missing); `reanudar`
/// is the resume time in ISO form, echoed verbatim into the mark and
/// truncated to seconds in the text (like the original quota notice).
#[must_use]
pub fn cuota_atender(
    marca: Option<&Value>,
    harness: &str,
    reanudar: &str,
    sesiones: &[String],
) -> Value {
    // An explicit JSON null is "no mark" (the bridge sends the file content
    // or null when missing); only an object counts as an existing mark.
    if marca.is_some_and(|m| !m.is_null()) {
        return json!({"creada": false});
    }
    let vistos: Vec<&str> = sesiones
        .iter()
        .map(String::as_str)
        .filter(|s| !s.is_empty())
        .collect();
    let ids = if vistos.is_empty() {
        "(ninguno)".to_string()
    } else {
        vistos.join(", ")
    };
    json!({
        "creada": true,
        "marca": {"harness": harness, "hasta": reanudar, "sesiones": sesiones},
        "texto": format!(
            "[aviso] cuota de {harness} agotada; se reanuda {}; {} devs murieron sin entregar: {ids}",
            relay_core::tiempo::iso_segundos(reanudar),
            sesiones.len(),
        ),
    })
}

/// Which stored ids come back on resume (never recomputed: exactly the mark).
#[must_use]
pub fn cuota_reencolados(marca: &Value, registros: &[Value]) -> Vec<String> {
    let sesiones: Vec<String> = marca
        .get("sesiones")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if sesiones.is_empty() {
        return Vec::new();
    }
    let por_sesion: HashMap<&str, &Value> = registros
        .iter()
        .filter_map(|e| Some((e.get("session")?.as_str()?, e)))
        .collect();
    let mut vistos = HashSet::new();
    let mut fuera = Vec::new();
    for sid in &sesiones {
        if !vistos.insert(sid) {
            continue;
        }
        if let Some(entry) = por_sesion.get(sid.as_str()) {
            if let Some(id) = entry.get("id").and_then(Value::as_str) {
                fuera.push(id.to_string());
            }
        }
    }
    fuera
}
