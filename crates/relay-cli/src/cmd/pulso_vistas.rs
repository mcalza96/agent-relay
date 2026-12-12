//! Pulse view helper (RUST-81): the next-interval factor over a photo,
//! used by the live panel. The rest of the `relay pulso` views died with
//! the bridge (PY-RESIDUO-PUENTE).
#![forbid(unsafe_code)]

use serde_json::Value;

/// Next-interval factor: doubled while the pulse itself is over budget.
pub fn tope(foto_v: &Value) -> u64 {
    let excedido = foto_v
        .get("relojes")
        .and_then(Value::as_array)
        .map(|rs| {
            rs.iter()
                .any(|r| r.get("excedido").and_then(Value::as_bool).unwrap_or(false))
        })
        .unwrap_or(false);
    if excedido {
        2
    } else {
        1
    }
}
