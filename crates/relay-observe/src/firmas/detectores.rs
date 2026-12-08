//! The four event detectors (RUST-84B).
//!
//! Each takes drained events and returns [`Firma`] lists sorted by key, with
//! at most 3 evidence items. Shapes mirror `scripts/core/signatures.py`
//! exactly (same thresholds, same key formats, same evidence caps).
#![forbid(unsafe_code)]

use super::eventos::{herramienta_evento, salida_de, tipo_herramienta};
use super::texto::{normalizar_comando, obs_id};
use super::Firma;
use serde_json::Value;
use std::collections::BTreeMap;

/// First word of the command, basename included (`ps -p 123` -> `ps`).
fn primera_palabra(cmd: &str) -> String {
    let primera = cmd.split_whitespace().next().unwrap_or("");
    primera.rsplit('/').next().unwrap_or("").to_string()
}

/// Waiting is polling, not stuck-agent friction: probing does not count.
fn es_espera(cmd: &str) -> bool {
    matches!(
        primera_palabra(cmd).as_str(),
        "true" | "echo" | "ps" | "sleep"
    )
}

/// Same action + same observation over `umbral` (StuckDetector scenario 1).
pub fn repeticion(eventos: &[Value], umbral: usize) -> Vec<Firma> {
    let mut grupos: BTreeMap<String, Vec<&Value>> = BTreeMap::new();
    for e in eventos {
        let cmd = e
            .get("comando")
            .and_then(Value::as_str)
            .or_else(|| e.get("accion").and_then(Value::as_str))
            .unwrap_or("");
        if cmd.is_empty() || es_espera(cmd) {
            continue;
        }
        let clave = format!("{} obs:{}", normalizar_comando(cmd), obs_id(&salida_de(e)));
        grupos.entry(clave).or_default().push(e);
    }
    grupos
        .into_iter()
        .filter(|(_, items)| items.len() >= umbral)
        .map(|(clave, items)| {
            let evidencia = items
                .iter()
                .take(3)
                .map(|i| {
                    normalizar_comando(
                        i.get("comando")
                            .and_then(Value::as_str)
                            .or_else(|| i.get("accion").and_then(Value::as_str))
                            .unwrap_or(""),
                    )
                })
                .collect();
            Firma::nueva("repeticion", clave, items.len(), evidencia)
        })
        .collect()
}

/// The tool failed: error state, or non-zero exit with usage output.
///
/// Key = tool + kind. A red command (pytest failing, exit 1) is not a tool
/// failure and does not count.
pub fn error_herramienta(eventos: &[Value]) -> Vec<Firma> {
    let mut grupos: BTreeMap<String, Vec<&Value>> = BTreeMap::new();
    for e in eventos {
        let obj = match e.as_object() {
            Some(o) => o,
            None => continue,
        };
        let salida = salida_de(e);
        let error = match obj.get("error") {
            Some(Value::String(s)) => s.clone(),
            _ => String::new(),
        };
        let exit = obj.get("exit").and_then(Value::as_i64);
        let hay_uso =
            exit.is_some_and(|n| n != 0) && super::eventos::es_uso(&format!("{error} {salida}"));
        if error.is_empty() && !hay_uso {
            continue;
        }
        let herramienta = herramienta_evento(e);
        if herramienta.is_empty() {
            continue;
        }
        let clave = format!(
            "{}:{}",
            herramienta,
            tipo_herramienta(&salida, &error, exit)
        );
        grupos.entry(clave).or_default().push(e);
    }
    grupos
        .into_iter()
        .map(|(clave, items)| {
            let evidencia = items
                .iter()
                .take(3)
                .map(|i| {
                    let s: String = salida_de(i).chars().take(120).collect();
                    if s.is_empty() {
                        i.get("error")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .chars()
                            .take(120)
                            .collect()
                    } else {
                        s
                    }
                })
                .collect();
            Firma::nueva("error_herramienta", clave, items.len(), evidencia)
        })
        .collect()
}

/// The turn died with `data.error`: one signature per error type.
pub fn error_turno(errores: &[Value]) -> Vec<Firma> {
    let mut grupos: BTreeMap<String, usize> = BTreeMap::new();
    for err in errores {
        let tipo = match err {
            Value::String(s) => s.clone(),
            Value::Object(o) => o
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            _ => String::new(),
        };
        if tipo.trim().is_empty() {
            continue;
        }
        *grupos.entry(tipo).or_default() += 1;
    }
    grupos
        .into_iter()
        .map(|(clave, n)| Firma::nueva("error_turno", clave, n, Vec::new()))
        .collect()
}

/// Count of `type == "compaction"` rows (accepts the count or the events).
pub fn compactacion(eventos: &Value) -> Vec<Firma> {
    let n = match eventos {
        Value::Number(n) => n.as_u64().unwrap_or(0) as usize,
        Value::Array(items) => items
            .iter()
            .filter(|e| match e {
                Value::Object(o) => o.get("tipo").and_then(Value::as_str) == Some("compaction"),
                Value::String(s) => s == "compaction",
                _ => false,
            })
            .count(),
        _ => 0,
    };
    if n < 1 {
        return Vec::new();
    }
    vec![Firma::nueva(
        "compactacion",
        "compaction".to_string(),
        n,
        Vec::new(),
    )]
}
