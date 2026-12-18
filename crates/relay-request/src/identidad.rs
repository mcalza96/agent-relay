//! The identity a delivery receipt shares with its launch record.

use serde_json::Value;

/// Keys a receipt must share with its launch record.
pub const IDENTIDAD: [&str; 7] = [
    "id",
    "project",
    "branch",
    "base",
    "gestion",
    "directory",
    "session",
];

/// The receipt contradicts its launch: an identity field present in both
/// and different. A field absent or `null` on either side is damage, not a
/// contradiction (2026-12-12: every launch since FUENTE-UNICA-R6 left its
/// receipt without `session` until the launcher fix, and `reubicar` writes
/// it back as `null`), and the record that still holds it stays the
/// reference.
#[must_use]
pub fn identidad_contradice(entry: &Value, data: &Value) -> bool {
    let dato = |v: &Value, k: &str| v.get(k).filter(|x| !x.is_null()).cloned();
    IDENTIDAD
        .iter()
        .any(|k| dato(data, k).is_some_and(|v| dato(entry, k).is_some_and(|e| v != e)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn par() -> (Value, Value) {
        let entry = json!({"id": "T-1--PM--001", "project": "/p", "branch": "dev/x", "base": "b",
            "gestion": "/g", "directory": "/wt", "session": "ses"});
        let mut data = entry.clone();
        data["status"] = json!("delivered");
        (entry, data)
    }

    #[test]
    fn an_identity_field_absent_from_the_receipt_is_not_a_contradiction() {
        let (entry, mut data) = par();
        if let Some(o) = data.as_object_mut() {
            o.remove("session");
        }
        assert!(!identidad_contradice(&entry, &data));
        data["branch"] = json!("otra");
        assert!(identidad_contradice(&entry, &data));
    }
}
