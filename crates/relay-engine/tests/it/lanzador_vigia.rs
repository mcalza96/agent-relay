//! The dev watcher without a drainer (RUST-91A-LANZADOR L3).

use relay_engine::lanzador::vigia::{NoInterrumpe, Ojos, Vigia};
use std::time::Duration;

#[derive(Default)]
struct Falso {
    reloj: i64,
    fin: i64,
    escribe_hasta: i64,
    tool: Option<(String, i64)>,
    sin_soporte: bool,
    /// `interrumpir` returns Ok but the process stays alive (idle session:
    /// the cut has no effect, which is what the watcher must verify).
    corte_sin_efecto: bool,
    avisos: Vec<String>,
    registro: Vec<String>,
    terminaciones: u32,
}

impl Ojos for Falso {
    fn tamano(&self) -> u64 {
        self.reloj.min(self.escribe_hasta) as u64
    }
    fn vivo(&self) -> bool {
        self.reloj < self.fin
    }
    fn herramienta(&self) -> Option<Option<(String, i64)>> {
        Some(self.tool.clone())
    }
    fn interrumpir(&mut self) -> Result<(), NoInterrumpe> {
        if self.sin_soporte {
            return Err(NoInterrumpe::NoSoportado);
        }
        if !self.corte_sin_efecto {
            self.fin = self.reloj;
        }
        Ok(())
    }
    fn terminar(&mut self) {
        self.terminaciones += 1;
        self.fin = self.reloj.min(self.fin);
    }
    fn avisar(&mut self, clase: &str, texto: &str) {
        self.avisos.push(format!(
            "{clase}: {}",
            &texto[..texto.find(':').unwrap_or(0) + 1]
        ));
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

#[test]
fn a_quiet_dev_is_cut_once_a_long_tool_is_reported_once_and_output_never_cuts() {
    let paso = Duration::from_secs(1);
    // Writes the whole time: never cut, no notice.
    let mut o = Falso {
        fin: 600_000,
        escribe_hasta: i64::MAX,
        ..Falso::default()
    };
    Vigia::nuevo("ses_a", "T", "PM-x", 60, 30.0, false, 300).vigilar(&mut o, paso);
    assert!(o.avisos.is_empty() && o.registro.is_empty());
    // Quiet without a tool: one cut reported at cut time; `eof` repeats nothing.
    let mut o = Falso {
        fin: i64::MAX,
        escribe_hasta: 10_000,
        ..Falso::default()
    };
    Vigia::nuevo("ses_b", "T", "PM-x", 60, 30.0, false, 300).vigilar(&mut o, paso);
    assert_eq!(o.registro, vec!["corte 60"]);
    assert_eq!(o.avisos, vec!["tecnico: [bloqueo] T ses_b:"]);
    // Quiet with a tool running 40 min: one notice to decision and the owner, no cut.
    let mut o = Falso {
        fin: 600_000,
        reloj: 40 * 60_000,
        escribe_hasta: 0,
        tool: Some(("bash".into(), 0)),
        ..Falso::default()
    };
    o.fin += o.reloj;
    Vigia::nuevo("ses_c", "T", "PM-x", 60, 30.0, true, 300).vigilar(&mut o, paso);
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
        fin: 300_000,
        escribe_hasta: 0,
        sin_soporte: true,
        ..Falso::default()
    };
    Vigia::nuevo("ses_d", "T", "PM-x", 60, 30.0, false, 300).vigilar(&mut o, paso);
    assert_eq!(o.registro, vec!["bloqueo 60"]);
    assert_eq!(o.avisos.len(), 1);
}

#[test]
fn a_cut_without_effect_terminates_once_after_the_grace_period() {
    let paso = Duration::from_secs(1);
    // `interrumpir` is Ok but the process stays alive and quiet: after the
    // grace period the watcher terminates it exactly once.
    let mut o = Falso {
        fin: i64::MAX,
        escribe_hasta: 10_000,
        corte_sin_efecto: true,
        ..Falso::default()
    };
    Vigia::nuevo("ses_e", "T", "PM-x", 60, 30.0, false, 300).vigilar(&mut o, paso);
    assert_eq!(o.terminaciones, 1);
    assert_eq!(o.registro.first().map(String::as_str), Some("corte 60"));
    assert!(
        o.registro.iter().any(|r| r.starts_with("terminado")),
        "registra terminado: {:?}",
        o.registro
    );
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
        fin: i64::MAX,
        corte_sin_efecto: true,
        ..Falso::default()
    };
    let mut v = Vigia::nuevo("ses_f", "T", "PM-x", 60, 30.0, false, 300);
    o.reloj = 60_000;
    v.silencio(&mut o);
    assert_eq!(o.registro, vec!["corte 60"]);
    o.reloj = 120_000;
    o.escribe_hasta = 5_000;
    v.silencio(&mut o);
    assert_eq!(o.terminaciones, 0);
    o.reloj = 400_000;
    v.silencio(&mut o);
    assert_eq!(o.terminaciones, 0, "la salida creció: no se termina");
    // Still quiet after the restarted grace: it terminates exactly once.
    o.reloj = 420_000;
    v.silencio(&mut o);
    assert_eq!(o.terminaciones, 1);
    v.silencio(&mut o);
    assert_eq!(o.terminaciones, 1, "terminar se llama una vez");
}

#[test]
fn eof_after_a_cut_emits_no_second_notice() {
    let mut o = Falso {
        fin: i64::MAX,
        escribe_hasta: 0,
        ..Falso::default()
    };
    let mut v = Vigia::nuevo("ses_g", "T", "PM-x", 60, 30.0, false, 300);
    o.reloj = 60_000;
    v.silencio(&mut o);
    assert_eq!(o.avisos.len(), 1, "el corte avisa al cortar");
    assert!(o.avisos[0].contains("[bloqueo]"));
    v.eof(&mut o);
    assert_eq!(o.avisos.len(), 1, "eof tras el corte no repite el aviso");
}
