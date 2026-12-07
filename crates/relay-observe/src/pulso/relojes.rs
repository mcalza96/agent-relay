//! Clock table over drained background-cost events (RUST-81).
//!
//! One row per clock in `relojes.claves` plus the pulse itself; a clock with
//! no runs in the hour shows up, never hides.
#![forbid(unsafe_code)]

use super::foto::pares;
use super::{mediana_f64, num, p90_f64, redondea3};
use crate::panel::format::nivel;
use serde_json::{json, Value};

fn fila_n(ev: &Value) -> i64 {
    match ev.get("n") {
        None | Some(Value::Null) => 1,
        Some(Value::Bool(_)) => 1,
        Some(Value::Number(n)) => n.as_f64().map(|x| x.trunc() as i64).unwrap_or(1),
        Some(Value::String(s)) => s.parse::<i64>().unwrap_or(1),
        Some(_) => 1,
    }
}

/// Clock rows for `[desde, ahora]` with the all-day CPU share.
pub fn relojes(payload: &Value, ahora: f64, desde: f64, hoy: f64) -> Vec<Value> {
    let costo = pares(payload, "costo");
    let mut por_tarea: std::collections::HashMap<String, Vec<(f64, Value)>> =
        std::collections::HashMap::new();
    for (t, ev) in &costo {
        por_tarea
            .entry(
                ev.get("tarea")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            )
            .or_default()
            .push((*t, ev.clone()));
    }
    let tarea_de = |t: &str| {
        por_tarea
            .get(t)
            .map(|v| v.iter().map(|(tt, e)| (*tt, e.clone())).collect::<Vec<_>>())
            .unwrap_or_default()
    };
    let cpu_resto: f64 = costo
        .iter()
        .filter(|(t, _)| desde <= *t && *t <= ahora)
        .filter(|(_, ev)| ev.get("tarea").and_then(Value::as_str).unwrap_or("") != "pulso")
        .map(|(_, ev)| ev.get("cpu_ms").and_then(num).unwrap_or(0.0))
        .sum();
    let cfg = payload.get("relojes").unwrap_or(&Value::Null);
    let claves: Vec<String> = cfg
        .get("claves")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let tarea_para = |clave: &str| {
        cfg.get("tareas")
            .and_then(|t| t.get(clave))
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    let periodo_para = |clave: &str| cfg.get("periodos").and_then(|t| t.get(clave)).and_then(num);
    let tope = cfg.get("tope_fraccion").and_then(num).unwrap_or(0.10);
    let mut salida: Vec<Value> = Vec::new();
    for clave in claves
        .iter()
        .map(String::as_str)
        .chain(std::iter::once("pulso"))
    {
        let es_pulso = clave == "pulso";
        let tarea = if es_pulso {
            Some("pulso".to_string())
        } else {
            tarea_para(clave)
        };
        let evs = tarea.as_deref().map(tarea_de).unwrap_or_default();
        let uno: Vec<(f64, Value)> = evs
            .iter()
            .filter(|(t, _)| desde <= *t && *t <= ahora)
            .cloned()
            .collect();
        let de_hoy: Vec<(f64, Value)> = evs
            .iter()
            .filter(|(t, _)| hoy <= *t && *t <= ahora)
            .cloned()
            .collect();
        let ultima = evs
            .iter()
            .map(|(t, _)| *t)
            .fold(None::<f64>, |a, b| Some(a.map_or(b, |x| x.max(b))));
        let periodo = if es_pulso { None } else { periodo_para(clave) };
        let atraso = match (ultima, periodo) {
            (Some(u), Some(p)) => Some(ahora - u - p),
            _ => None,
        };
        let razon = match (atraso, periodo) {
            (Some(a), Some(p)) if p != 0.0 => Some(a / p),
            _ => None,
        };
        let cpu_1h: f64 = uno
            .iter()
            .map(|(_, ev)| ev.get("cpu_ms").and_then(num).unwrap_or(0.0))
            .sum();
        let cpu_hoy: f64 = de_hoy
            .iter()
            .map(|(_, ev)| ev.get("cpu_ms").and_then(num).unwrap_or(0.0))
            .sum();
        let fraccion = if es_pulso && cpu_resto != 0.0 {
            Some(cpu_1h / cpu_resto)
        } else {
            None
        };
        let excedido = fraccion.is_some_and(|f| f > tope);
        let durs: Vec<f64> = uno
            .iter()
            .map(|(_, ev)| ev.get("duracion_ms").and_then(num).unwrap_or(0.0))
            .collect();
        salida.push(json!({
            "reloj": if es_pulso { "pulso".to_string() } else { clave.strip_suffix("_intervalo_s").unwrap_or(clave).to_string() },
            "clave": clave,
            "tarea": tarea,
            "cada": periodo.map(Value::from).unwrap_or(Value::Null),
            "ultima": ultima.map(Value::from).unwrap_or(Value::Null),
            "atraso": atraso.map(Value::from).unwrap_or(Value::Null),
            "nivel": if excedido { "malo".to_string() } else { nivel("atraso", razon).to_string() },
            "corridas": if uno.is_empty() { Value::Null } else { Value::from(uno.iter().map(|(_, ev)| fila_n(ev)).sum::<i64>()) },
            "p50": mediana_f64(durs.clone()).map(Value::from).unwrap_or(Value::Null),
            "p90": p90_f64(durs).map(Value::from).unwrap_or(Value::Null),
            "omitidas": if uno.is_empty() { Value::Null } else {
                Value::from(uno.iter().map(|(_, ev)| if ev.get("resultado").and_then(Value::as_str).unwrap_or("").starts_with("omitido") { fila_n(ev) } else { 0 }).sum::<i64>())
            },
            "cpu_ms": Value::from(redondea3(cpu_hoy)),
            "fraccion": fraccion.map(Value::from).unwrap_or(Value::Null),
            "excedido": excedido,
        }));
    }
    salida
}
