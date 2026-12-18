//! Devs y muestreo nativo de tokens (TOKENS-MUESTREO-NATIVO).
//!
//! El muestreo vive en [`tokens`]: una pasada por sesión del registro,
//! totales por el puerto del harness y relevo sobre el tope por el mismo
//! puerto.

pub(crate) mod devs;
pub(crate) mod formato;
pub mod tokens;

use serde_json::{json, Value};

/// Dispatch of the `relay observar` derivation (its CLI bridge entry died in PY-RESIDUO-PUENTE; the panel uses this library directly).
pub fn ejecutar_op(payload: &Value) -> Result<Value, String> {
    let op = payload
        .get("op")
        .and_then(Value::as_str)
        .ok_or_else(|| "observar: falta \"op\"".to_string())?;
    match op {
        "dev-filas" => {
            let pedidos: Vec<Value> = payload
                .get("pedidos")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            Ok(json!({"filas": devs::filas(&pedidos)}))
        }
        "dev-tabla" => Ok(json!({"texto": devs::tabla(
            payload.get("filas").and_then(Value::as_array).cloned().unwrap_or_default(),
            payload.get("gestion").and_then(Value::as_str).unwrap_or(""),
            payload.get("detalle").and_then(Value::as_str).unwrap_or(""),
            payload.get("desde").and_then(Value::as_str),
        )})),
        "tokens-dif" => Ok(tokens::diferencia(payload)),
        otro => Err(format!("observar: op desconocido {otro:?}")),
    }
}
