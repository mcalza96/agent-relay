//! RUST-66 A2: the receipt writer front (port of `store.proyectar_recibo`).

use relay_request::recibo_escritor::{actualizar, aplicar, Cambio};
use serde_json::{json, Value};
use std::path::Path;

fn cambio(a: Option<&str>, datos: Value) -> Cambio {
    Cambio {
        a: a.map(str::to_string),
        datos: datos.as_object().cloned().unwrap_or_default(),
        ..Cambio::default()
    }
}

#[test]
fn a_missing_receipt_needs_a_target_state() {
    let err = aplicar("p", Value::Null, &cambio(None, json!({"retenido": "m"})));
    assert_eq!(err, Err("falta una entrega con commit".to_string()));
}

#[test]
fn a_final_receipt_is_never_updated() {
    for estado in ["closed", "descartado"] {
        let err = aplicar(
            "p",
            json!({"status": estado}),
            &cambio(None, json!({"x": 1})),
        );
        assert_eq!(
            err,
            Err(format!(
                "el recibo está en «{estado}»: only open receipts are updated; to keep a commit open a new order: `relay inbox lanzar <inbox> --ticket <ticket> --prompt <prompt> --retry <sha> --causa <causa>`"
            ))
        );
    }
}

#[test]
fn the_state_never_travels_in_the_data() {
    let err = aplicar(
        "p",
        json!({"status": "delivered"}),
        &cambio(None, json!({"status": "x"})),
    );
    assert!(err.is_err_and(|e| e.contains("the state goes in `a`")));
}

#[test]
fn a_stale_photo_is_refused_with_the_callers_message() {
    let mut c = cambio(None, json!({"x": 1}));
    c.esperado = Some(json!({"status": "en_gate"}));
    c.mensaje_cambio = Some("cambió".to_string());
    assert_eq!(
        aplicar("p", json!({"status": "delivered"}), &c),
        Err("cambió".to_string())
    );
}

#[test]
fn moving_back_to_open_only_from_the_allowed_sources() {
    let ok = aplicar(
        "p",
        json!({"status": "en_gate"}),
        &cambio(Some("lanzado"), json!({})),
    );
    assert_eq!(ok.map(|m| m["status"].clone()), Ok(json!("lanzado")));
    let err = aplicar(
        "p",
        json!({"status": "delivered"}),
        &cambio(Some("sin_entrega"), json!({})),
    );
    assert_eq!(
        err,
        Err("transición delivered → sin_entrega no permitida".to_string())
    );
    let err = aplicar("p", Value::Null, &cambio(Some("lanzado"), json!({})));
    assert_eq!(
        err,
        Err("transición lanzado → lanzado no permitida".to_string())
    );
    // A `Caido` receipt never goes back to work directly: its return is
    // the retry chain (`Reintentado`, a new attempt), so the gate
    // write-back stays refused fail-closed (COMPROMISO-SIN-SALIDA).
    let err = aplicar(
        "p",
        json!({"status": "sin_entrega"}),
        &cambio(Some("lanzado"), json!({})),
    );
    assert_eq!(
        err,
        Err("transición sin_entrega → lanzado no permitida".to_string())
    );
}

/// VIGIA-SIN-FALSO-CAIDO: a delivery merges onto a `Caido` receipt — the
/// gate's green verdict still records its delivery instead of relaunching.
#[test]
fn a_delivery_merges_onto_a_caido_receipt() {
    let ok = aplicar(
        "p",
        json!({"status": "sin_entrega"}),
        &cambio(Some("delivered"), json!({"commit": "c1"})),
    );
    assert_eq!(ok.map(|m| m["status"].clone()), Ok(json!("delivered")));
}

#[test]
fn closing_needs_a_verified_retirement_or_no_merge() {
    let err = aplicar(
        "p",
        json!({"status": "delivered"}),
        &cambio(Some("closed"), json!({})),
    );
    assert!(err.is_err_and(|e| e.contains("sin retiro verificado")));
    let ok = aplicar(
        "p",
        json!({"status": "delivered"}),
        &cambio(Some("closed"), json!({"sin_merge": true})),
    );
    assert!(ok.is_ok());
    let ok = aplicar(
        "p",
        json!({"status": "delivered", "verified": true}),
        &cambio(Some("closed"), json!({})),
    );
    assert!(ok.is_ok());
    // `cerrar` stores the integrated SHA there, as Python did.
    let ok = aplicar(
        "p",
        json!({"status": "verified", "verified": "abc123"}),
        &cambio(Some("closed"), json!({})),
    );
    assert!(ok.is_ok());
}

#[test]
fn back_to_the_gate_from_no_delivery_needs_the_worktree_head() {
    let err = aplicar(
        "p",
        json!({"status": "sin_entrega", "directory": "/no/existe"}),
        &cambio(Some("en_gate"), json!({})),
    );
    assert!(err.is_err_and(|e| e.contains("exige el commit del worktree")));
}

#[test]
fn removed_keys_go_before_the_merge_and_the_id_is_kept() {
    let mut c = cambio(None, json!({"b": 2}));
    c.quitar = vec!["a".to_string()];
    let m = aplicar("p", json!({"status": "delivered", "a": 1}), &c);
    assert_eq!(
        m.map(Value::Object),
        Ok(json!({"status": "delivered", "b": 2, "id": "p"}))
    );
}

/// The projected receipt read back from the table (FUENTE-UNICA-R4: the
/// projector writes no compat file any more).
fn leer(root: &Path) -> Value {
    let Ok(base) = relay_log::conectar(&relay_log::ruta_db(root)) else {
        return Value::Null;
    };
    let Ok(pid) = relay_core::ids::PedidoId::nuevo("P-1") else {
        return Value::Null;
    };
    relay_log::mostrar_recibo(&base, root, &pid)
        .ok()
        .flatten()
        .unwrap_or(Value::Null)
}

#[test]
fn update_writes_the_receipt_through_the_projection() {
    let Ok(dir) = tempfile::tempdir() else {
        panic!("tempdir");
    };
    let root = dir.path();
    let _ = std::fs::create_dir_all(root.join(".lanzar"));
    let recibo = json!({"id": "P-1", "status": "delivered", "commit": "a".repeat(40)});
    let _ = std::fs::write(root.join(".lanzar/P-1.delivery"), recibo.to_string());
    let r = actualizar(root, "P-1", &cambio(None, json!({"retenido": "m"})), "test");
    assert!(r.is_ok(), "{r:?}");
    let v = leer(root);
    assert_eq!(
        (v["retenido"].clone(), v["status"].clone()),
        (json!("m"), json!("delivered"))
    );
}
