//! RUST-65: the `resume` reaction over receipts (decision only; the
//! notice and the receipt write stay in the Python rule).

#![allow(clippy::unwrap_used)]

use relay_engine::lanzador::encolar::Puerto;
use relay_engine::reacciones::{
    ociosa, resume, trabajando, viveza_de, Entrada, Razon, Resume, Viveza,
};
use serde_json::{json, Value};

const TOPE: f64 = 600.0;

fn decide(datos: Value, de: Value, vivo: bool, inicio: f64) -> Option<Resume> {
    resume(&Entrada {
        datos: &datos,
        de: &de,
        vivo,
        actividad: false,
        inicio: Some(inicio),
        ahora: 10_000.0,
        tope_s: TOPE,
    })
}

/// M-20195: un commit sin entregar o un `entregar` vivo no es «detenido»,
/// así que no abre el encargo «sin commit ni dependencia».
#[test]
fn recent_activity_keeps_the_notice_closed() {
    let (datos, de) = (lanzado(), json!([]));
    let e = Entrada {
        datos: &datos,
        de: &de,
        vivo: false,
        actividad: true,
        inicio: Some(0.0),
        ahora: 10_000.0,
        tope_s: TOPE,
    };
    assert_eq!(resume(&e), None);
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
        Viveza::NoConsultable(Razon::TiendaMuda)
    );
    let s = sin_puerto();
    assert_eq!(
        ver(Some(&json!("ses_da94402fcffe")), None, Some(&s), |_| true),
        Viveza::NoConsultable(Razon::TiendaMuda)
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
        Viveza::NoConsultable(Razon::SinReporte)
    );
    assert_eq!(
        ver(
            Some(&json!("ses_da94402fcffe")),
            Some("claude"),
            Some(&o),
            |_| true
        ),
        Viveza::NoConsultable(Razon::SinReporte)
    );
    assert_eq!(
        ver(Some(&uuid), Some("codex"), Some(&o), |_| true),
        Viveza::NoConsultable(Razon::SinReporte)
    );
    assert_eq!(
        ver(Some(&uuid), Some("opencode"), Some(&o), |_| true),
        Viveza::NoConsultable(Razon::SinReporte)
    );
    assert_eq!(
        ver(Some(&uuid), None, Some(&o), |_| true),
        Viveza::NoConsultable(Razon::SinReporte)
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
        Viveza::NoConsultable(Razon::SinReporte),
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

/// A port that only carries the agent's own report (ESTADO-POR-HOOKS): no
/// session store answers.
struct Reportado(Option<relay_log::estado_agente::Reporte>);

impl Puerto for Reportado {
    fn corriendo(&self, _entry: &Value) -> Option<bool> {
        None
    }
    fn estado(&self, _sid: &str) -> Option<&'static str> {
        None
    }
    fn turno_ok(&self, _sid: &str) -> bool {
        false
    }
    fn reporte(&self, _sid: &str) -> Option<relay_log::estado_agente::Reporte> {
        self.0.clone()
    }
}

fn reporte(estado: &str, proceso: Option<(u32, u64)>) -> Reportado {
    Reportado(Some(relay_log::estado_agente::Reporte {
        estado: estado.into(),
        proceso,
        ts: "t".into(),
    }))
}

/// This test process, as a hook would name it.
fn yo() -> (u32, u64) {
    let pid = std::process::id();
    (pid, relay_core::proceso::inicio(pid).unwrap())
}

// ESTADO-POR-HOOKS (a): the agent's own working/idle report decides life
// and idleness while its process runs, with no session store and no
// recorded dev process; a report whose process is gone proves nothing.
#[test]
fn el_reporte_del_hook_decide_sin_tienda_ni_proceso_registrado() {
    let claude = json!({"session": "3f9a8b7c-1d2e-4f5a-9b8c-7d6e5f4a3b2c", "harness": "claude"});
    let corre = |pid: u32, desde: u64| (pid, desde) == (7, 100);
    let trabajando = reporte("working", Some((7, 100)));
    let ocioso = reporte("idle", Some((7, 100)));
    let ido = reporte("working", Some((7, 99)));
    let sin_pid = reporte("working", None);
    assert_eq!(
        viveza_de(&claude, Some(&trabajando), |_| false, corre),
        Viveza::Viva
    );
    assert_eq!(
        viveza_de(&claude, Some(&ocioso), |_| false, corre),
        Viveza::Viva
    );
    assert_eq!(
        viveza_de(&claude, Some(&ido), |_| false, corre),
        Viveza::NoConsultable(Razon::SinReporte),
        "a report whose process ended falls back to the other evidence"
    );
    assert_eq!(
        viveza_de(&claude, Some(&sin_pid), |_| false, corre),
        Viveza::NoConsultable(Razon::SinReporte)
    );
    let mio = yo();
    assert!(ociosa(&claude, Some(&reporte("idle", Some(mio)))));
    assert!(!ociosa(&claude, Some(&reporte("working", Some(mio)))));
    assert!(!ociosa(&claude, Some(&reporte("waiting", Some(mio)))));
}

// ESTADO-POR-HOOKS (b): without any hook report, store or recorded process
// the life is not verifiable, says why, and still holds its quota slot.
#[test]
fn sin_hooks_no_verificable_con_razon_y_cuenta_para_el_cupo() {
    let claude = json!({"session": "3f9a8b7c-1d2e-4f5a-9b8c-7d6e5f4a3b2c", "harness": "claude"});
    let nada = Reportado(None);
    let v = viveza_de(&claude, Some(&nada), |_| true, |_, _| true);
    assert_eq!(v, Viveza::NoConsultable(Razon::SinReporte));
    assert_eq!(Razon::SinReporte.as_str(), "sin-reporte");
    assert_eq!(
        relay_engine::lanzador::vivos::corriendo(Some(&nada), &claude),
        None
    );
    assert!(relay_engine_base::vida::Vida::Desconocido.cuenta(true));
}

// ESTADO-POR-HOOKS (a), end to end: the fact `relay borde` stores in
// `eventos.db` is what the production port reads.
#[test]
fn el_puerto_real_lee_el_reporte_de_eventos_db() {
    let dir = tempfile::tempdir().unwrap();
    let inbox = dir.path().join("inbox");
    std::fs::create_dir_all(inbox.join(".relay")).unwrap();
    let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).unwrap();
    let sid = "3f9a8b7c-1d2e-4f5a-9b8c-7d6e5f4a3b2c";
    relay_log::estado_agente::reportar(&base, sid, "idle", Some(yo()), "t").unwrap();
    drop(base);
    let puerto = relay_engine::lanzador::encolar::PuertoHarness::new(&inbox, None);
    let claude = json!({"session": sid, "harness": "claude"});
    assert_eq!(
        viveza_de(
            &claude,
            Some(&puerto),
            relay_core::proceso::viva,
            relay_core::proceso::sigue
        ),
        Viveza::Viva
    );
    assert!(ociosa(&claude, Some(&puerto)));
}

/// A port carrying one report whose store read is forbidden: proves the
/// report answers alone (ESTADO-POR-HOOKS-OPENCODE a).
struct SoloReporte(relay_log::estado_agente::Reporte);

impl Puerto for SoloReporte {
    fn corriendo(&self, _entry: &Value) -> Option<bool> {
        None
    }
    fn estado(&self, _sid: &str) -> Option<&'static str> {
        panic!("the store must not be read when the agent reported");
    }
    fn turno_ok(&self, _sid: &str) -> bool {
        false
    }
    fn reporte(&self, _sid: &str) -> Option<relay_log::estado_agente::Reporte> {
        Some(self.0.clone())
    }
}

// ESTADO-POR-HOOKS-OPENCODE (a): an idle event of opencode changes the
// liveness without reading the session store.
#[test]
fn el_idle_de_opencode_decide_sin_leer_la_tienda() {
    let opencode = json!({"session": "ses_d7f0aa3d8ffelWLN0lOQKBI8uP"});
    let ocioso = SoloReporte(relay_log::estado_agente::Reporte {
        estado: "idle".into(),
        proceso: Some(yo()),
        ts: "t".into(),
    });
    assert_eq!(
        viveza_de(&opencode, Some(&ocioso), |_| true, |_, _| true),
        Viveza::Viva
    );
}

/// The agent's report beside what its store answers (`None`: unreadable).
struct ReporteYTienda(&'static str, Option<&'static str>);

impl Puerto for ReporteYTienda {
    fn corriendo(&self, _entry: &Value) -> Option<bool> {
        None
    }
    fn estado(&self, _sid: &str) -> Option<&'static str> {
        self.1
    }
    fn turno_ok(&self, _sid: &str) -> bool {
        false
    }
    fn reporte(&self, _sid: &str) -> Option<relay_log::estado_agente::Reporte> {
        Some(relay_log::estado_agente::Reporte {
            estado: self.0.into(),
            proceso: Some(yo()),
            ts: "t".into(),
        })
    }
}

// OCIOSA-EXIGE-TIENDA: opencode reports the end of a turn and never the
// start of the next one, so an `idle` report stays there while a later turn
// runs. The store must show no open turn too.
#[test]
fn an_idle_report_is_idle_only_when_the_store_agrees() {
    let opencode = json!({"session": "ses_d7f0aa3d8ffelWLN0lOQKBI8uP"});
    let idle = |tienda| ReporteYTienda("idle", tienda);
    assert!(
        !ociosa(&opencode, Some(&idle(Some("ocupada")))),
        "a turn runs in the store: the report is older than it"
    );
    assert!(ociosa(&opencode, Some(&idle(Some("inactiva")))));
    assert!(
        !ociosa(&opencode, Some(&idle(None))),
        "an unreadable store proves no idleness"
    );
    assert!(
        ociosa(&opencode, Some(&idle(Some("muerta")))),
        "a session gone from the store holds no turn: its process can stop"
    );
}

// The count of the panel and the load sample: a turn or an unreadable store
// holds the slot; idle, or an orphaned turn (the store reads it `inactiva`)
// whose process ended, frees it.
#[test]
fn trabajando_counts_a_turn_and_frees_an_idle_or_dead_dev() {
    let dev = json!({"session": "ses_d7f0aa3d8ffelWLN0lOQKBI8uP"});
    for (tienda, espera) in [
        (Some("ocupada"), true),
        (None, true),
        (Some("inactiva"), false),
        (Some("muerta"), false),
    ] {
        let p = ReporteYTienda("idle", tienda);
        assert_eq!(trabajando(&dev, Some(&p)), espera, "{tienda:?}");
    }
    assert!(trabajando(&dev, Some(&ocupada())));
    assert!(trabajando(&dev, Some(&sin_puerto())));
    assert!(!trabajando(&dev, Some(&inactiva())));
    assert!(!trabajando(&dev, Some(&muerta())));
}

// ESTADO-POR-HOOKS-OPENCODE (b): SessionEnd of claude is a terminal fact:
// Muerta even while the process it named still runs (with `--bg` the hook's
// `$PPID` may be the supervisor), and idle for the delivered-dev closure.
#[test]
fn el_fin_de_sesion_de_claude_es_muerta_aunque_su_pid_siga() {
    let claude = json!({"session": "3f9a8b7c-1d2e-4f5a-9b8c-7d6e5f4a3b2c", "harness": "claude"});
    let fin = reporte("ended", Some((7, 100)));
    let corre = |_: u32, _: u64| true;
    assert_eq!(
        viveza_de(&claude, Some(&fin), |_| true, corre),
        Viveza::Muerta
    );
    assert!(ociosa(&claude, Some(&fin)));
}
