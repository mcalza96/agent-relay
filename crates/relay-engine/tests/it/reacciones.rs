//! RUST-65: the `resume` reaction over receipts (decision only; the
//! notice and the receipt write stay in the Python rule).

#![allow(clippy::unwrap_used)]

use relay_engine::lanzador::encolar::Puerto;
use relay_engine::reacciones::{ociosa, resume, viveza_de, Entrada, Resume, Viveza};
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
fn resume_typed_names_the_wait_effect() {
    assert_eq!(
        decide(lanzado(), json!([]), false, 0.0),
        Some(Resume::Esperar { de: None })
    );
    assert_eq!(
        decide(lanzado(), json!(["D"]), false, 0.0),
        Some(Resume::Esperar {
            de: Some("D".to_string())
        })
    );
}

/// [`viveza_de`] of a record with only `session`/`harness` and no recorded
/// dev process: the reading the retired session-only `viveza` gave
/// (VIVEZA-INACTIVA-NO-ES-MUERTA kept one public owner).
fn ver(
    sesion: Option<&Value>,
    harness: Option<&str>,
    puerto: Option<&dyn Puerto>,
    pid_vivo: impl Fn(i32) -> bool,
) -> Viveza {
    let registro = json!({"session": sesion.cloned().unwrap_or(Value::Null), "harness": harness});
    viveza_de(&registro, puerto, pid_vivo, |_, _| false)
}

/// The one liveness: the harness port says whether a named session runs
/// (`ocupada` alive, `inactiva`/`muerta` not, unanswerable fail-closed);
/// a pid is probed as before; no session is not alive.
struct PuertoFalso {
    estado: Option<&'static str>,
}

impl Puerto for PuertoFalso {
    fn corriendo(&self, _entry: &Value) -> Option<bool> {
        self.estado.map(|e| e == "ocupada")
    }
    fn estado(&self, _sid: &str) -> Option<&'static str> {
        self.estado
    }
    fn turno_ok(&self, _sid: &str) -> bool {
        false
    }
}

fn ocupada() -> PuertoFalso {
    PuertoFalso {
        estado: Some("ocupada"),
    }
}

fn inactiva() -> PuertoFalso {
    PuertoFalso {
        estado: Some("inactiva"),
    }
}

fn muerta() -> PuertoFalso {
    PuertoFalso {
        estado: Some("muerta"),
    }
}

fn sin_puerto() -> PuertoFalso {
    PuertoFalso { estado: None }
}

#[test]
fn solo_ocupada_esta_viva_idle_o_muerta_no() {
    let o = ocupada();
    assert_eq!(
        ver(Some(&json!("ses_da94402fcffe")), None, Some(&o), |_| false),
        Viveza::Viva
    );
    let i = inactiva();
    assert_eq!(
        ver(Some(&json!("ses_da94402fcffe")), None, Some(&i), |_| true),
        Viveza::Muerta
    );
    let m = muerta();
    assert_eq!(
        ver(Some(&json!("ses_da94402fcffe")), None, Some(&m), |_| true),
        Viveza::Muerta
    );
    // Without a port to ask, a named session is never alive-by-shape:
    // it is kept fail-closed, saying why.
    assert_eq!(
        ver(Some(&json!("ses_da94402fcffe")), None, None, |_| true),
        Viveza::NoConsultable
    );
    let s = sin_puerto();
    assert_eq!(
        ver(Some(&json!("ses_da94402fcffe")), None, Some(&s), |_| true),
        Viveza::NoConsultable
    );
    assert_eq!(
        ver(Some(&json!("")), None, Some(&o), |_| true),
        Viveza::Muerta
    );
    assert_eq!(
        ver(Some(&Value::Null), None, Some(&o), |_| true),
        Viveza::Muerta
    );
    assert_eq!(ver(None, None, Some(&o), |_| true), Viveza::Muerta);
}

#[test]
fn un_pid_vivo_o_muerto_sigue_como_hoy() {
    let o = ocupada();
    assert_eq!(
        ver(Some(&json!(42)), None, Some(&o), |p| p == 42),
        Viveza::Viva
    );
    assert_eq!(
        ver(Some(&json!(42)), None, Some(&o), |_| false),
        Viveza::Muerta
    );
    // The pid probe never needs the harness port.
    assert_eq!(ver(Some(&json!(42)), None, None, |p| p == 42), Viveza::Viva);
    assert_eq!(ver(Some(&json!(42)), None, None, |_| false), Viveza::Muerta);
}

// A session of another harness is never dead through the opencode port:
// without a port for that harness — or a sid that is not of the
// opencode shape — the answer is `NoConsultable`, never `Muerta`.
#[test]
fn harness_ajeno_al_opencode_nunca_es_muerta() {
    let o = ocupada();
    let uuid = json!("3f9a8b7c-1d2e-4f5a-9b8c-7d6e5f4a3b2c");
    assert_eq!(
        ver(Some(&uuid), Some("claude"), Some(&o), |_| true),
        Viveza::NoConsultable
    );
    assert_eq!(
        ver(
            Some(&json!("ses_da94402fcffe")),
            Some("claude"),
            Some(&o),
            |_| true
        ),
        Viveza::NoConsultable
    );
    assert_eq!(
        ver(Some(&uuid), Some("codex"), Some(&o), |_| true),
        Viveza::NoConsultable
    );
    assert_eq!(
        ver(Some(&uuid), Some("opencode"), Some(&o), |_| true),
        Viveza::NoConsultable
    );
    assert_eq!(
        ver(Some(&uuid), None, Some(&o), |_| true),
        Viveza::NoConsultable
    );
}

// A harness without a session reader (grok, claude) is answered by the dev
// process its launch recorded: alive while that same process runs, dead
// once it ends or its pid belongs to a later process. Without the record
// it stays `NoConsultable`; a harness that answers is never overridden.
#[test]
fn sin_lector_de_sesion_responde_el_proceso_del_dev() {
    let o = ocupada();
    let grok = |dev: Value| json!({"session": "56a8388e-7870-40c0-a69c-25a226c6cb87", "harness": "grok", "dev": dev});
    let corre = |pid: u32, desde: u64| pid == 7 && desde == 100;
    assert_eq!(
        viveza_de(
            &grok(json!({"pid": 7, "inicio": 100})),
            Some(&o),
            |_| true,
            corre
        ),
        Viveza::Viva
    );
    assert_eq!(
        viveza_de(
            &grok(json!({"pid": 7, "inicio": 99})),
            Some(&o),
            |_| true,
            corre
        ),
        Viveza::Muerta,
        "a reused pid is another process"
    );
    assert_eq!(
        viveza_de(
            &grok(json!({"pid": 8, "inicio": 100})),
            Some(&o),
            |_| true,
            corre
        ),
        Viveza::Muerta
    );
    assert_eq!(
        viveza_de(&grok(Value::Null), Some(&o), |_| true, corre),
        Viveza::NoConsultable,
        "an older receipt without the process keeps failing closed"
    );
    let opencode = json!({"session": "ses_da94402fcffe", "dev": {"pid": 8, "inicio": 1}});
    assert_eq!(
        viveza_de(&opencode, Some(&o), |_| true, corre),
        Viveza::Viva,
        "the opencode port answers first"
    );
}

// VIVEZA-INACTIVA-NO-ES-MUERTA: `inactiva` is not dead. `opencode run`
// closes its turn while it waits on a background command (TESTS-DIR-AISLADO,
// pid 45961 alive, store idle 17:48:22Z, escalated at 17:51Z): with the
// recorded dev process still running the dev lives; once that process ends
// (or without a record) the idle session is dead. A running turn lives even
// with the recorded process gone (a wake-resumed turn runs in the service).
#[test]
fn inactiva_con_el_proceso_del_dev_vivo_esta_viva() {
    let i = inactiva();
    let o = ocupada();
    let corre = |pid: u32, desde: u64| pid == 45961 && desde == 100;
    let dev = |pid: u32| json!({"session": "ses_da94402fcffe", "dev": {"pid": pid, "inicio": 100}});
    assert_eq!(
        viveza_de(&dev(45961), Some(&i), |_| false, corre),
        Viveza::Viva
    );
    assert_eq!(
        viveza_de(&dev(7), Some(&i), |_| false, corre),
        Viveza::Muerta
    );
    assert_eq!(
        viveza_de(
            &json!({"session": "ses_da94402fcffe"}),
            Some(&i),
            |_| false,
            corre
        ),
        Viveza::Muerta,
        "an idle session without a recorded process reads as before"
    );
    assert_eq!(viveza_de(&dev(7), Some(&o), |_| false, corre), Viveza::Viva);
    let m = muerta();
    assert_eq!(
        viveza_de(&dev(45961), Some(&m), |_| false, corre),
        Viveza::Muerta,
        "an archived or missing session stays dead"
    );
}

// The closure's idle reading is the store's own `inactiva`, never a guess:
// a running turn, a dead session or a harness without a reader is not idle.
#[test]
fn ociosa_solo_con_el_turno_cerrado_en_su_harness() {
    let sesion = json!({"session": "ses_da94402fcffe"});
    assert!(ociosa(&sesion, Some(&inactiva())));
    assert!(!ociosa(&sesion, Some(&ocupada())));
    assert!(!ociosa(&sesion, Some(&muerta())));
    assert!(!ociosa(&sesion, Some(&sin_puerto())));
    let grok = json!({"session": "56a8388e-7870-40c0-a69c-25a226c6cb87", "harness": "grok"});
    assert!(!ociosa(&grok, Some(&inactiva())));
}
