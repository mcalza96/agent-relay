//! `worktree.clasificar` and `worktree.retiro` ops (RUST-53B).
//!
//! Split from [`crate::ops`] by the 400-line cap: the bridge runs the `git`
//! reads, the decision lives here so unit tests answer without processes.
#![forbid(unsafe_code)]

use serde_json::{json, Value};

/// `worktree.clasificar`: the class of a worktree from gathered evidence.
///
/// `adelanto` is only read when `ancestro` is false.
pub(crate) fn worktree_clasificar_op(payload: &Value) -> Value {
    let clase = if payload
        .get("ocupado")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        "en_uso"
    } else if !payload
        .get("existe")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        "ausente"
    } else if !payload
        .get("porcelain")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .is_empty()
    {
        "sucia"
    } else if !payload
        .get("ancestro")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        "adelantada"
    } else {
        "removible"
    };
    json!({
        "clase": clase,
        "adelanto": payload.get("adelanto").and_then(Value::as_u64).unwrap_or(0),
    })
}

/// `worktree.retiro`: keep or retire a terminal worktree.
///
/// Pure over receipt state, class and age; the bridge executes (conserve,
/// unlock, remove) and prints the line.
pub(crate) fn worktree_retiro_op(payload: &Value) -> Value {
    use relay_git::worktree::{Class, Verdict};
    let clase = match payload.get("clase").and_then(Value::as_str).unwrap_or("") {
        "sucia" => Class::Dirty,
        "adelantada" => Class::Ahead(payload.get("adelanto").and_then(Value::as_u64).unwrap_or(0)),
        "en_uso" => Class::InUse,
        "ausente" => Class::Missing,
        _ => Class::Removable,
    };
    let veredicto = Verdict::decide(
        payload.get("estado").and_then(Value::as_str).unwrap_or(""),
        payload
            .get("terminal")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        payload
            .get("integrada")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        &clase,
        payload.get("horas").and_then(Value::as_f64).unwrap_or(0.0),
        payload
            .get("tope_horas")
            .and_then(Value::as_f64)
            .unwrap_or(24.0),
    );
    match veredicto {
        Verdict::Keep(motivo) => json!({"decision": "quedarse", "motivo": motivo}),
        Verdict::Retire { conserve } => json!({"decision": "retirar", "conservar": conserve}),
    }
}

#[cfg(test)]
mod pruebas {
    use super::{worktree_clasificar_op, worktree_retiro_op};
    use serde_json::{json, Value};

    fn clase(carga: serde_json::Value) -> String {
        worktree_clasificar_op(&carga)
            .get("clase")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    }

    #[test]
    fn clasificar_lee_la_misma_tabla_que_el_barrido() {
        assert_eq!(clase(json!({"ocupado": true, "existe": true})), "en_uso");
        assert_eq!(clase(json!({"ocupado": false, "existe": false})), "ausente");
        assert_eq!(clase(json!({"existe": true, "porcelain": " M x"})), "sucia");
        assert_eq!(
            clase(json!({"existe": true, "porcelain": "", "ancestro": false, "adelanto": 3})),
            "adelantada"
        );
        assert_eq!(
            clase(json!({"existe": true, "porcelain": "", "ancestro": true})),
            "removible"
        );
    }

    fn retiro(clase: &str, horas: f64) -> (String, bool) {
        let r = worktree_retiro_op(&json!({
            "estado": "superseded", "terminal": true, "integrada": false,
            "clase": clase, "horas": horas, "tope_horas": 24.0,
        }));
        (
            r.get("decision")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            r.get("conservar").and_then(Value::as_bool).unwrap_or(false),
        )
    }

    #[test]
    fn retiro_conserva_sucio_y_respeta_joven() {
        assert_eq!(retiro("removible", 48.0), ("retirar".to_string(), false));
        assert_eq!(retiro("sucia", 48.0), ("retirar".to_string(), true));
        assert_eq!(retiro("removible", 1.0).0, "quedarse".to_string());
        assert_eq!(retiro("en_uso", 99.0).0, "quedarse".to_string());
    }
}
