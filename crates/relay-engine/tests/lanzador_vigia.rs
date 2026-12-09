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
    avisos: Vec<String>,
    registro: Vec<String>,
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
        self.fin = self.reloj;
        Ok(())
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
    Vigia::nuevo("ses_a", "T", "PM-x", 60, 30.0, false).vigilar(&mut o, paso);
    assert!(o.avisos.is_empty() && o.registro.is_empty());
    // Quiet without a tool: one cut, then the end is a block for the PM.
    let mut o = Falso {
        fin: i64::MAX,
        escribe_hasta: 10_000,
        ..Falso::default()
    };
    Vigia::nuevo("ses_b", "T", "PM-x", 60, 30.0, false).vigilar(&mut o, paso);
    assert_eq!(o.registro, vec!["corte 60", "bloqueo 60"]);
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
    Vigia::nuevo("ses_c", "T", "PM-x", 60, 30.0, true).vigilar(&mut o, paso);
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
    Vigia::nuevo("ses_d", "T", "PM-x", 60, 30.0, false).vigilar(&mut o, paso);
    assert_eq!(o.registro, vec!["bloqueo 60"]);
    assert_eq!(o.avisos.len(), 1);
}
