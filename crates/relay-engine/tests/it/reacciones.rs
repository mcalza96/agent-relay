//! RUST-65: the `resume` reaction over receipts (decision only; the
//! notice and the receipt write stay in the Python rule).

#![allow(clippy::unwrap_used)]

use relay_engine::reacciones::{op_resume, resume, sesion_viva, Entrada, Resume};
use serde_json::{json, Value};

const TOPE: f64 = 600.0;

fn decide(datos: Value, de: Value, vivo: bool, inicio: f64) -> Option<Resume> {
    resume(&Entrada {
        datos: &datos,
        de: &de,
        vivo,
        inicio: Some(inicio),
        ahora: 10_000.0,
        tope_s: TOPE,
    })
}

fn lanzado() -> Value {
    json!({"id": "T-1--PM-x--1", "status": "lanzado"})
}

#[test]
fn a_stopped_request_waits_on_its_open_dependency_or_without_cause() {
    assert_eq!(
        decide(lanzado(), json!(["DEP-2", "DEP-1"]), false, 0.0),
        Some(Resume::Esperar {
            de: Some("DEP-1".into())
        })
    );
    assert_eq!(
        decide(lanzado(), json!("DEP-9"), false, 0.0),
        Some(Resume::Esperar {
            de: Some("DEP-9".into())
        })
    );
    assert_eq!(
        decide(lanzado(), json!([]), false, 0.0),
        Some(Resume::Esperar { de: None })
    );
}

#[test]
fn a_live_dev_a_commit_a_sent_notice_or_too_soon_does_nothing() {
    assert_eq!(decide(lanzado(), json!([]), true, 0.0), None);
    let mut con_commit = lanzado();
    con_commit["commit"] = json!("a".repeat(40));
    assert_eq!(decide(con_commit, json!([]), false, 0.0), None);
    let mut enviado = lanzado();
    enviado["resume_enviado"] = json!("DEP-1");
    assert_eq!(decide(enviado, json!([]), false, 0.0), None);
    assert_eq!(
        decide(lanzado(), json!([]), false, 10_000.0 - TOPE + 1.0),
        None
    );
    assert_eq!(decide(lanzado(), json!([]), false, 20_000.0), None);
}

#[test]
fn terminal_receipts_do_nothing() {
    for status in ["descartado", "delivered", "closed"] {
        let datos = json!({"status": status});
        assert_eq!(decide(datos, json!([]), false, 0.0), None, "{status}");
    }
}

#[test]
fn the_wait_resumes_once_its_dependency_closes() {
    let mut esperando = lanzado();
    esperando["espera"] = json!({"regla": "resume", "tipo": "ticket", "de": "DEP-1",
                                 "desde": 1.0, "commit": null});
    assert_eq!(
        decide(esperando.clone(), json!(["DEP-1"]), false, 0.0),
        None
    );
    assert_eq!(
        decide(esperando.clone(), json!([]), false, 0.0),
        Some(Resume::Retomar { de: "DEP-1".into() })
    );
    esperando["espera"]["tipo"] = json!("sin-causa");
    assert_eq!(decide(esperando, json!([]), false, 0.0), None);
}

#[test]
fn the_bridge_op_names_the_effect_and_requires_the_clock() {
    let carga = |de: Value| {
        json!({"datos": lanzado(), "de": de, "vivo": false, "inicio": 0.0,
               "ahora": 10_000.0, "tope_s": TOPE})
    };
    assert_eq!(
        op_resume(&carga(json!([]))).unwrap(),
        json!({"efecto": "esperar", "tipo": "sin-causa", "de": null})
    );
    assert_eq!(
        op_resume(&carga(json!(["D"]))).unwrap(),
        json!({"efecto": "esperar", "tipo": "ticket", "de": "D"})
    );
    let sin_reloj = json!({"datos": lanzado(), "tope_s": TOPE});
    assert_eq!(
        op_resume(&sin_reloj).unwrap_err(),
        "reaccion.resume: falta ahora"
    );
}

/// A named harness session (opencode `ses_…`) counts as alive; a pid is
/// probed; no session is not alive (2026-12-08: two live opencode devs were
/// announced as stopped because only a numeric pid was accepted).
#[test]
fn named_session_is_alive_pid_is_probed_none_is_not() {
    assert!(sesion_viva(Some(&json!("ses_da94402fcffe")), |_| false));
    assert!(sesion_viva(Some(&json!(42)), |p| p == 42));
    assert!(!sesion_viva(Some(&json!(42)), |_| false));
    assert!(!sesion_viva(Some(&json!("")), |_| true));
    assert!(!sesion_viva(Some(&Value::Null), |_| true));
    assert!(!sesion_viva(None, |_| true));
}
