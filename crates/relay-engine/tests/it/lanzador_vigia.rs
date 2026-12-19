//! The dev watcher without a drainer (RUST-91A-LANZADOR L3). Liveness and
//! the grace-period kill ride the shared fake child; the rest stays on the
//! eyes double.

use relay_core::entorno::Proceso;
use relay_core::testkit::FalsoProceso;
use relay_engine::lanzador::vigia::{NoInterrumpe, Ojos, Vigia};
use std::cell::Cell;
use std::time::Duration;

#[derive(Default)]
struct Falso {
    reloj: i64,
    escribe_hasta: i64,
    tool: Option<(String, i64)>,
    sin_soporte: bool,
    reanuda: bool,
    reanudaciones: usize,
    proceso: bool,
    /// Watched pid the last `proceso_vivo` was asked about.
    proceso_pid: Cell<u32>,
    avisos: Vec<String>,
    textos: Vec<String>,
    registro: Vec<String>,
}

impl Ojos for Falso {
    fn tamano(&self) -> u64 {
        self.reloj.min(self.escribe_hasta) as u64
    }
    fn herramienta(&self) -> Option<Option<(String, i64)>> {
        Some(self.tool.clone())
    }
    fn interrumpir(&mut self) -> Result<(), NoInterrumpe> {
        if self.sin_soporte {
            return Err(NoInterrumpe::NoSoportado);
        }
        Ok(())
    }
    fn reanudar(&mut self) -> bool {
        if !self.reanuda {
            return false;
        }
        self.reanudaciones += 1;
        true
    }
    fn proceso_vivo(&self, vigilado: u32) -> bool {
        self.proceso_pid.set(vigilado);
        self.proceso
    }
    fn avisar(&mut self, clase: &str, texto: &str) {
        self.avisos.push(format!(
            "{clase}: {}",
            &texto[..texto.find(':').unwrap_or(0) + 1]
        ));
        self.textos.push(texto.to_string());
    }
    fn registrar(&mut self, sin_s: u64, accion: &str, _: &str) {
        self.registro.push(format!("{accion} {sin_s}"));
    }
    fn ahora_ms(&self) -> i64 {
        self.reloj
    }
    fn dormir(&mut self, d: Duration) {
        self.reloj += d.as_millis() as i64;
    }
}

/// Fake child ending at `fin_ms` of the eyes' clock: the suite drives both
/// clocks in lockstep, like `vigilar` does on every step.
fn dormido(fin_ms: i64) -> FalsoProceso {
    FalsoProceso::dormido(7, fin_ms as f64 / 1000.0)
}

/// Advances the fake sleep to the eyes' clock.
fn sincronizar(o: &Falso, p: &mut FalsoProceso) {
    p.fijar_ahora(o.reloj as f64 / 1000.0);
}

fn terminados(o: &Falso) -> usize {
    o.registro
        .iter()
        .filter(|l| l.starts_with("terminado"))
        .count()
}

#[test]
fn a_quiet_dev_is_cut_then_terminated_a_long_tool_is_reported_once_and_output_never_cuts() {
    let paso = Duration::from_secs(1);
    // Writes the whole time: never cut, no notice; the child outlives the run.
    let mut o = Falso {
        escribe_hasta: i64::MAX,
        ..Falso::default()
    };
    let mut p = dormido(600_000);
    sincronizar(&o, &mut p);
    Vigia::nuevo("ses_a", "T", "PM-x", 60, 30.0, false, 300).vigilar(&mut o, &mut p, paso);
    assert!(o.avisos.is_empty() && o.registro.is_empty());
    // Quiet without a tool: one cut at cut time, then the grace-period kill;
    // `eof` repeats nothing.
    let mut o = Falso {
        escribe_hasta: 10_000,
        ..Falso::default()
    };
    let mut p = dormido(i64::MAX / 1000);
    sincronizar(&o, &mut p);
    Vigia::nuevo("ses_b", "T", "PM-x", 60, 30.0, false, 300).vigilar(&mut o, &mut p, paso);
    assert_eq!(o.registro, vec!["corte 60", "terminado 360"]);
    assert_eq!(o.avisos, vec!["tecnico: [bloqueo] T ses_b:"]);
    // Quiet with a tool running 40 min: one notice to decision and the owner, no cut.
    let mut o = Falso {
        reloj: 40 * 60_000,
        escribe_hasta: 0,
        tool: Some(("bash".into(), 0)),
        ..Falso::default()
    };
    let mut p = dormido(o.reloj + 600_000);
    sincronizar(&o, &mut p);
    Vigia::nuevo("ses_c", "T", "PM-x", 60, 30.0, true, 300).vigilar(&mut o, &mut p, paso);
    assert_eq!(
        o.avisos,
        vec![
            "decision: [bloqueo] ses_c (PM-x):",
            "al-dueno: [bloqueo] ses_c (PM-x):"
        ]
    );
    assert!(o.registro.is_empty());
    // A harness that cannot interrupt: one block, no cut.
    let mut o = Falso {
        escribe_hasta: 0,
        sin_soporte: true,
        ..Falso::default()
    };
    let mut p = dormido(300_000);
    sincronizar(&o, &mut p);
    Vigia::nuevo("ses_d", "T", "PM-x", 60, 30.0, false, 300).vigilar(&mut o, &mut p, paso);
    assert_eq!(o.registro, vec!["bloqueo 60"]);
    assert_eq!(o.avisos.len(), 1);
}

#[test]
fn a_cut_without_effect_terminates_once_after_the_grace_period() {
    let paso = Duration::from_secs(1);
    // `interrumpir` is Ok but the child stays alive and quiet: after the
    // grace period the watcher terminates it exactly once.
    let mut o = Falso {
        escribe_hasta: 10_000,
        ..Falso::default()
    };
    let mut p = dormido(i64::MAX / 1000);
    sincronizar(&o, &mut p);
    Vigia::nuevo("ses_e", "T", "PM-x", 60, 30.0, false, 300).vigilar(&mut o, &mut p, paso);
    assert_eq!(terminados(&o), 1);
    assert_eq!(o.registro.first().map(String::as_str), Some("corte 60"));
    assert_eq!(
        o.avisos.iter().filter(|a| a.contains("[bloqueo]")).count(),
        1,
        "un solo [bloqueo] por corte: {:?}",
        o.avisos
    );
}

#[test]
fn output_growth_before_the_grace_period_cancels_termination() {
    // Cut at t=60s; output grows at t=120s, so past the original grace
    // deadline (t=360s) nothing is terminated: the grace restarts.
    let mut o = Falso {
        escribe_hasta: 0,
        ..Falso::default()
    };
    let mut p = dormido(i64::MAX / 1000);
    let mut v = Vigia::nuevo("ses_f", "T", "PM-x", 60, 30.0, false, 300);
    o.reloj = 60_000;
    sincronizar(&o, &mut p);
    v.silencio(&mut o, &mut p);
    assert_eq!(o.registro, vec!["corte 60"]);
    o.reloj = 120_000;
    o.escribe_hasta = 5_000;
    sincronizar(&o, &mut p);
    v.silencio(&mut o, &mut p);
    assert_eq!(terminados(&o), 0);
    o.reloj = 400_000;
    sincronizar(&o, &mut p);
    v.silencio(&mut o, &mut p);
    assert_eq!(terminados(&o), 0, "la salida creció: no se termina");
    // Still quiet after the restarted grace: it terminates exactly once.
    o.reloj = 420_000;
    sincronizar(&o, &mut p);
    v.silencio(&mut o, &mut p);
    assert_eq!(terminados(&o), 1);
    v.silencio(&mut o, &mut p);
    assert_eq!(terminados(&o), 1, "matar se llama una vez");
}

#[test]
fn a_live_dev_process_holds_the_silence_and_restarts_the_clock_when_it_ends() {
    let mut o = Falso {
        proceso: true,
        ..Falso::default()
    };
    let mut p = dormido(i64::MAX / 1000);
    let mut v = Vigia::nuevo("ses_h", "T", "PM-x", 60, 30.0, false, 300);
    // Two plazos of silence with the dev's process alive: no cut, no notice.
    o.reloj = 60_000;
    sincronizar(&o, &mut p);
    v.silencio(&mut o, &mut p);
    o.reloj = 120_000;
    sincronizar(&o, &mut p);
    v.silencio(&mut o, &mut p);
    assert!(
        o.avisos.is_empty() && o.registro.is_empty(),
        "un proceso vivo del dev no corta ni avisa: {:?} {:?}",
        o.avisos,
        o.registro
    );
    assert_eq!(o.proceso_pid.get(), 7, "se pregunta por el pid vigilado");
    // It ends: the tick that sees it end only restarts the clock.
    o.proceso = false;
    o.reloj = 180_000;
    sincronizar(&o, &mut p);
    v.silencio(&mut o, &mut p);
    assert!(
        o.avisos.is_empty() && o.registro.is_empty(),
        "el plazo corre desde el fin del proceso, no desde el último mensaje"
    );
    // One plazo later the silence is the dev's again: cut as before.
    o.reloj = 240_000;
    sincronizar(&o, &mut p);
    v.silencio(&mut o, &mut p);
    assert_eq!(o.registro, vec!["corte 60"]);
}

#[test]
fn eof_after_a_cut_emits_no_second_notice() {
    let mut o = Falso {
        escribe_hasta: 0,
        ..Falso::default()
    };
    let mut p = dormido(i64::MAX / 1000);
    let mut v = Vigia::nuevo("ses_g", "T", "PM-x", 60, 30.0, false, 300);
    o.reloj = 60_000;
    sincronizar(&o, &mut p);
    v.silencio(&mut o, &mut p);
    assert_eq!(o.avisos.len(), 1, "el corte avisa al cortar");
    assert!(o.avisos[0].contains("[bloqueo]"));
    v.eof(&mut o);
    assert_eq!(o.avisos.len(), 1, "eof tras el corte no repite el aviso");
}

#[test]
fn a_cut_resumes_the_session_once_and_only_a_second_cut_reports_the_retry() {
    let mut o = Falso {
        escribe_hasta: 0,
        reanuda: true,
        ..Falso::default()
    };
    let mut p = dormido(i64::MAX / 1000);
    let mut v = Vigia::nuevo("ses_r", "T", "PM-x", 60, 30.0, false, 300);
    // First cut: one resume, no notice, and the retry shows in the log.
    o.reloj = 60_000;
    sincronizar(&o, &mut p);
    v.silencio(&mut o, &mut p);
    assert_eq!(o.reanudaciones, 1);
    assert!(
        o.avisos.is_empty(),
        "el primer corte no avisa: {:?}",
        o.avisos
    );
    assert_eq!(o.registro, vec!["reintento 60"]);
    // The retry goes silent too: a second cut reports once, naming it.
    o.reloj = 120_000;
    sincronizar(&o, &mut p);
    v.silencio(&mut o, &mut p);
    assert_eq!(o.reanudaciones, 1, "se reanuda una sola vez");
    assert_eq!(o.avisos.len(), 1);
    assert!(
        o.textos[0].contains("ya hubo un reintento"),
        "el aviso nombra el reintento: {}",
        o.textos[0]
    );
    assert_eq!(o.registro, vec!["reintento 60", "corte 120"]);
    // No third resume, no repeated notice.
    o.reloj = 180_000;
    sincronizar(&o, &mut p);
    v.silencio(&mut o, &mut p);
    assert_eq!(o.reanudaciones, 1);
    assert_eq!(o.avisos.len(), 1);
}

#[test]
fn a_harness_without_resume_reports_the_cut_at_once() {
    let mut o = Falso {
        escribe_hasta: 0,
        ..Falso::default()
    };
    let mut p = dormido(i64::MAX / 1000);
    let mut v = Vigia::nuevo("ses_n", "T", "PM-x", 60, 30.0, false, 300);
    o.reloj = 60_000;
    sincronizar(&o, &mut p);
    v.silencio(&mut o, &mut p);
    assert_eq!(o.reanudaciones, 0);
    assert_eq!(
        o.avisos.len(),
        1,
        "sin capacidad de reanudar avisa al cortar"
    );
    assert!(o.textos[0].contains("no hay reintento"));
    assert_eq!(o.registro, vec!["corte 60"]);
}
