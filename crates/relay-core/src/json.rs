//! Shared JSON field readers (epic net-reduce, NR-ENGINE-TEXTO).

use serde_json::Value;

/// The dominant `texto` shape: a missing or non-string field reads as `""`.
pub fn texto<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

/// The field when it is a string (empty included); `None` when missing
/// or not a string.
#[must_use]
pub fn texto_opt<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str)
}

/// The field when it is a non-empty string; `None` when missing, not a
/// string or empty.
#[must_use]
pub fn texto_lleno<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str).filter(|s| !s.is_empty())
}

/// A truthy JSON value: anything but null, false, zero or blank.
#[must_use]
pub fn es_verdad(valor: Option<&Value>) -> bool {
    match valor {
        None | Some(Value::Null) | Some(Value::Bool(false)) => false,
        Some(Value::Number(n)) => !n.as_u64().is_some_and(|u| u == 0),
        Some(Value::String(s)) => !s.trim().is_empty(),
        Some(_) => true,
    }
}
