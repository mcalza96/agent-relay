//! Diferencia de muestras de tokens de PO/PM (RUST-84C).
//!
//! El bucle (`wakeup/token_samples.py`) sigue en Python: solo el puerto del
//! harness puede leer la sesión. Por sesión delega a `tokens-dif` el cálculo
//! puro (diferencia contra la muestra anterior y marca de hueco); el puente
//! arma la fila, escribe y ejecuta el relevo.

use super::formato::{entero, iso_con_offset, offset_minutos};
use serde_json::{json, Value};

const CLAVES: [&str; 3] = ["entrada", "cache", "salida"];

/// `tokens-dif`: diferencia y hueco para una sesión.
///
/// Entrada: `{anterior: {ts, totales} | null, totales: {...} | null,
/// ts: f64, intervalo: f64, ahora_iso: str}`.
/// Salida: `{dif: {...} | null, hueco: bool, desde: str | null,
/// hasta: str | null, escribir: bool}`: `escribir` dice si la sesión deja
/// fila (la primera muestra con dato es solo línea base; el CIEGO ya
/// informado no se repite).
pub(crate) fn diferencia(p: &Value) -> Value {
    let ts = p.get("ts").and_then(Value::as_f64).unwrap_or(0.0);
    let intervalo = p.get("intervalo").and_then(Value::as_f64).unwrap_or(0.0);
    let ahora_iso = p.get("ahora_iso").and_then(Value::as_str).unwrap_or("");
    let totales = p.get("totales").unwrap_or(&Value::Null);
    let anterior = p.get("anterior").unwrap_or(&Value::Null);
    let base = anterior.get("totales").unwrap_or(&Value::Null);
    let totales_ok = CLAVES.iter().all(|c| entero(&totales[c]).is_some());
    let base_ok = base.is_object() && CLAVES.iter().all(|c| entero(&base[c]).is_some());
    let dif = if totales_ok && base_ok {
        let d: Vec<(String, i64)> = CLAVES
            .iter()
            .map(|c| {
                (
                    c.to_string(),
                    totales[c].as_i64().unwrap_or(0) - base[c].as_i64().unwrap_or(0),
                )
            })
            .collect();
        if d.iter().all(|(_, v)| *v >= 0) {
            let mut m = serde_json::Map::new();
            for (k, v) in d {
                m.insert(k, json!(v));
            }
            Value::Object(m)
        } else {
            Value::Null
        }
    } else {
        Value::Null
    };
    // El salto mira nulidad como el Python viejo (`anterior is None and
    // totales is not None`; `totales is None and base is None and anterior
    // is not None`): la validez de enteros solo decide `dif`.
    let primera_con_dato = anterior.is_null() && !totales.is_null();
    let ciego_repetido = !anterior.is_null() && totales.is_null() && base.is_null();
    let escribir = !(primera_con_dato || ciego_repetido);
    let prev_ts = anterior.get("ts").and_then(Value::as_f64);
    let hueco = prev_ts.is_some_and(|t| ts - t > 2.0 * intervalo);
    let off = offset_minutos(ahora_iso);
    let (desde, hasta) = if hueco {
        (
            Value::from(iso_con_offset(prev_ts.unwrap_or(0.0), off)),
            Value::from(iso_con_offset(ts, off)),
        )
    } else {
        (Value::Null, Value::Null)
    };
    json!({"dif": dif, "hueco": hueco, "desde": desde, "hasta": hasta, "escribir": escribir})
}
