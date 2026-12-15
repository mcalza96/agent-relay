//! Shared JSON field readers (epic net-reduce, NR-ENGINE-TEXTO).

use serde_json::Value;

/// The dominant `texto` shape: a missing or non-string field reads as `""`.
pub fn texto<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

/// A truthy JSON value: anything but null, false or a blank string
/// (NR-HOMONIMOS-A1: single home of the `reconciliar`/`cola` homonyms;
/// whitespace-only motive strings read as absent).
#[must_use]
pub fn es_verdad(v: &Value) -> bool {
    match v {
        Value::Null | Value::Bool(false) => false,
        Value::String(s) => !s.trim().is_empty(),
        _ => true,
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use serde_json::json;

    #[test]
    fn verdad_cubre_bordes() {
        assert!(es_verdad(&json!(true)));
        assert!(es_verdad(&json!("motivo M-1")));
        assert!(es_verdad(&json!(0)));
        assert!(!es_verdad(&json!(null)));
        assert!(!es_verdad(&json!(false)));
        assert!(!es_verdad(&json!("")));
        assert!(!es_verdad(&json!("   ")));
    }
}
