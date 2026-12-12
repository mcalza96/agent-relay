//! Shared JSON field readers (epic net-reduce, NR-ENGINE-TEXTO).

use serde_json::Value;

/// The dominant `texto` shape: a missing or non-string field reads as `""`.
pub fn texto<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}
