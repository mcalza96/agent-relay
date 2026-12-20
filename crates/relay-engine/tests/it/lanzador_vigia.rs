//! The dev watcher without a drainer (RUST-91A-LANZADOR L3). Liveness rides
//! the shared fake child; the rest stays on the eyes double. Silence only
//! notices (DEV-VIDA-INTENTO point 1): it never interrupts nor kills.

use relay_core::entorno::Proceso;
use relay_core::testkit::FalsoProceso;
use relay_engine_lanzador::lanzador::vigia::{Ojos, Vigia};
use std::cell::Cell;
use std::time::Duration;

#[derive(Default)]
struct Falso {
    reloj: i64,
    escribe_hasta: i64,
    /// When > 0 and the clock reaches it, one more byte is written: a new
    /// silence stretch starts.
    reanuda_en: i64,
    tool: Option<(String, i64)>,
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
        if self.reanuda_en > 0 && self.reloj >= self.reanuda_en {
            self.escribe_hasta = self.reloj + 1;
            self.reanuda_en = 0;
        }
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

#[test]
fn output_never_notices() {
    let mut o = Falso {
        escribe_hasta: i64::MAX,
        ..Falso::default()
    };
    let mut p = dormido(600_000);
    sincronizar(&o, &mut p);
    Vigia::nuevo("ses_a", "T", "PM-x", 60, 30.0, 10.0, false).vigilar(
        &mut o,
        &mut p,
        Duration::from_secs(1),
    );
    assert!(o.avisos.is_empty() && o.registro.is_empty());
}

#[test]
fn silence_notices_once_per_stretch_and_never_cuts() {
    // Output until t=700 s, then nothing: the stretch starts there and the
    // notice comes 10 min later, once. At t=1400 s one more byte re-arms it.
    let mut o = Falso {
        escribe_hasta: 700_000,
        reanuda_en: 1_400_000,
        ..Falso::default()
    };
    let mut p = dormido(2_600_000);
    sincronizar(&o, &mut p);
    Vigia::nuevo("ses_b", "T", "PM-x", 60, 30.0, 10.0, false).vigilar(
        &mut o,
        &mut p,
        Duration::from_secs(1),
    );
    assert_eq!(o.registro, vec!["silencio 600", "silencio 600"]);
    assert_eq!(o.avisos.len(), 2, "{:?}", o.avisos);
    assert!(
        o.textos.iter().all(|t| t.contains("no interrumpe")),
        "{:?}",
        o.textos
    );
    assert!(
        !o.registro
            .iter()
            .any(|l| l.starts_with("corte") || l.starts_with("terminado")),
        "el vigía no corta ni mata: {:?}",
        o.registro
    );
}

#[test]
fn a_long_tool_is_reported_once() {
    let mut o = Falso {
        reloj: 40 * 60_000,
        escribe_hasta: 0,
        tool: Some(("bash".into(), 0)),
        ..Falso::default()
    };
    let mut p = dormido(o.reloj + 600_000);
    sincronizar(&o, &mut p);
    Vigia::nuevo("ses_c", "T", "PM-x", 60, 30.0, 10.0, true).vigilar(
        &mut o,
        &mut p,
        Duration::from_secs(1),
    );
    assert_eq!(
        o.avisos,
        vec![
            "decision: [bloqueo] ses_c (PM-x):",
            "al-dueno: [bloqueo] ses_c (PM-x):"
        ]
    );
    assert!(o.registro.is_empty());
}

#[test]
fn a_live_dev_process_holds_the_silence_and_restarts_the_clock_when_it_ends() {
    let mut o = Falso {
        proceso: true,
        ..Falso::default()
    };
    let mut p = dormido(i64::MAX / 1000);
    let mut v = Vigia::nuevo("ses_h", "T", "PM-x", 60, 30.0, 1.0, false);
    // Two plazos of silence with the dev's process alive: no notice.
    o.reloj = 60_000;
    sincronizar(&o, &mut p);
    v.silencio(&mut o, &mut p);
    o.reloj = 120_000;
    sincronizar(&o, &mut p);
    v.silencio(&mut o, &mut p);
    assert!(
        o.avisos.is_empty() && o.registro.is_empty(),
        "un proceso vivo del dev no avisa: {:?} {:?}",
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
    // One plazo later the silence is the dev's again: one notice.
    o.reloj = 240_000;
    sincronizar(&o, &mut p);
    v.silencio(&mut o, &mut p);
    assert_eq!(o.registro, vec!["silencio 60"]);
}
