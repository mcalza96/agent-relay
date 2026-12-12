//! Shared readers for a string field of a JSON value (epic net-reduce).
//!
//! One home for the `valor.get(clave).and_then(Value::as_str)` shape copied
//! across the engine and the CLI. The primitive stays policy-free: callers
//! keep their own empty-string filter, default, or owned conversion, so
//! adopting it never changes behavior.

use serde_json::Value;

/// A string field of a JSON object: `None` when missing or not a string.
#[must_use]
pub fn texto<'a>(datos: &'a Value, clave: &str) -> Option<&'a str> {
    datos.get(clave).and_then(Value::as_str)
}

/// Owned variant of [`texto`]: `None` when missing or not a string.
#[must_use]
pub fn texto_string(datos: &Value, clave: &str) -> Option<String> {
    texto(datos, clave).map(str::to_string)
}
