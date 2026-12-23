//! Photo assembly: merges of today, load, stuck rows and sessions (RUST-81).
//!
//! Pure derivation over the drained payload the caller gathers.
#![forbid(unsafe_code)]

use super::num;
use super::sellos::merges_de_lineas;
use serde_json::{json, Value};

/// Borrowed `(time, event)` pairs over one drained array in the payload.
///
/// Returns references into `payload`, never clones: one panel refresh used
/// to duplicate ~25 MB of `Value`s per project through this helper.
fn pares<'a>(payload: &'a Value, clave: &str) -> Vec<(f64, &'a Value)> {
    static NULO: Value = Value::Null;
    payload
        .get(clave)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|par| {
                    let t = num(par.get(0)?)?;
                    Some((t, par.get(1).unwrap_or(&NULO)))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Merges in `[desde, hasta]`: from the `git_log` lines, or from the merge
/// gate rows when the payload carries no log.
fn merges_ventana(payload: &Value, desde: f64, hasta: f64) -> usize {
    match payload.get("git_log").and_then(Value::as_array) {
        Some(lineas) => {
            let textos: Vec<&str> = lineas.iter().filter_map(Value::as_str).collect();
            merges_de_lineas(&textos, desde, hasta).len()
        }
        None => {
            let mut vistos: std::collections::HashSet<String> = std::collections::HashSet::new();
            for (t, ev) in pares(payload, "gates") {
                if !(desde <= t && t <= hasta) {
                    continue;
                }
                if ev.get("etapa").and_then(Value::as_str) != Some("mergear-total") {
                    continue;
                }
                if ev.get("resultado").and_then(Value::as_str) != Some("ok") {
                    continue;
                }
                vistos.insert(format!(
                    "{}|{}|{}",
                    ev.get("ticket").map(|v| v.to_string()).unwrap_or_default(),
                    ev.get("pr").map(|v| v.to_string()).unwrap_or_default(),
                    ev.get("inicio").map(|v| v.to_string()).unwrap_or_default()
                ));
            }
            vistos.len()
        }
    }
}

/// One project's photo over its drained payload.
pub fn foto(payload: &Value) -> Value {
    let ahora = payload.get("ahora_ts").and_then(num).unwrap_or(0.0);
    let hoy = payload.get("hoy_ts").and_then(num).unwrap_or(0.0);
    let tz = payload.get("tz_offset_s").and_then(num).unwrap_or(0.0);
    json!({
        "merges_hoy": merges_ventana(payload, hoy, ahora),
        "rechazados": payload.get("rechazados").cloned().unwrap_or_else(|| json!([])),
        "ahora": {
            "carga": super::carga::carga(payload, ahora, tz),
            "atascos": super::carga::atascos(payload, ahora),
        },
        "sesiones": payload.get("muestra").map(super::roles::sesiones).unwrap_or(Value::Null),
    })
}
