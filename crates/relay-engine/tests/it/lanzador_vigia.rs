//! The dev watcher without a drainer (RUST-91A-LANZADOR L3). Liveness rides
//! the shared fake child; the rest stays on the eyes double. Silence only
//! notices (DEV-VIDA-INTENTO point 1): it never interrupts nor kills.

use relay_core::entorno::Proceso;
use relay_core::testkit::FakeProcess;
use relay_engine_lanzador::lanzador::vigia::{Fondo, Ojos, Vigia};
use std::cell::Cell;
use std::collections::BTreeSet;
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
    /// The dev's own commands still alive after its CLI ended.
    fondo: Vec<Fondo>,
    /// Commands already resumed (the once-per-command mark).
    reanudados: BTreeSet<String>,
    /// Resume messages the harness took.
    reanudado: Vec<String>,
    /// The harness refuses the resume.
    rehusar: bool,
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
    fn fondo(&self, _vigilado: u32) -> Vec<Fondo> {
        self.fondo.clone()
    }
    fn reanudar(&mut self, mensaje: &str) -> bool {
        if self.rehusar {
            return false;
        }
        self.reanudado.push(mensaje.to_string());
        true
    }
    fn ya_reanudado(&self, clave: &str) -> bool {
        self.reanudados.contains(clave)
    }
    fn marcar_reanudado(&mut self, clave: &str) {
        self.reanudados.insert(clave.to_string());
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
fn dormido(fin_ms: i64) -> FakeProcess {
    FakeProcess::asleep(7, fin_ms as f64 / 1000.0)
}

/// Advances the fake sleep to the eyes' clock.
fn sincronizar(o: &Falso, p: &mut FakeProcess) {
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
fn silence_is_logged_once_per_stretch_and_never_notified() {
    // Output until t=700 s, then nothing: the stretch starts there and,
    // 10 min later, the silence lands only in the watcher log — a fact,
    // never a mailbox row (AVISOS-SOLO-ACCION). At t=1400 s one more
    // byte re-arms it.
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
    assert!(
        o.avisos.is_empty(),
        "silence writes no mailbox row: {:?}",
        o.avisos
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

/// DEV-NO-CIERRA-ESPERANDO: a turn that ends with its own command alive is
/// resumed in the same session, once per command, instead of ending the
/// request; a command already resumed never repeats.
#[test]
fn a_turn_ending_with_its_own_command_alive_resumes_once() {
    let mut o = Falso {
        fondo: vec![Fondo {
            clave: "200:1000".into(),
            comando: "cargo nextest -p relay-engine".into(),
        }],
        ..Falso::default()
    };
    let mut p = dormido(1_000);
    sincronizar(&o, &mut p);
    Vigia::nuevo("ses_f", "T", "PM-x", 60, 30.0, 10.0, false).vigilar(
        &mut o,
        &mut p,
        Duration::from_secs(1),
    );
    assert_eq!(o.reanudado.len(), 1, "{:?}", o.reanudado);
    assert!(
        o.reanudado[0].contains("cargo nextest -p relay-engine"),
        "{}",
        o.reanudado[0]
    );
    assert_eq!(o.registro, vec!["reanudado 0"]);
    // A second watcher over the same command: the mark keeps it to once.
    let mut p2 = dormido(1_000);
    sincronizar(&o, &mut p2);
    Vigia::nuevo("ses_f", "T", "PM-x", 60, 30.0, 10.0, false).vigilar(
        &mut o,
        &mut p2,
        Duration::from_secs(1),
    );
    assert_eq!(o.reanudado.len(), 1);
}

/// DEV-NO-CIERRA-ESPERANDO: a shell and its child are two rows of the same
/// command: one CLI end resumes once, naming both, and marks both keys.
#[test]
fn a_shell_and_its_child_resume_once_with_all_commands() {
    let mut o = Falso {
        fondo: vec![
            Fondo {
                clave: "200:1000".into(),
                comando: "/bin/zsh -c while sleep 5".into(),
            },
            Fondo {
                clave: "201:1000".into(),
                comando: "cargo nextest -p relay-engine".into(),
            },
        ],
        ..Falso::default()
    };
    let mut p = dormido(1_000);
    sincronizar(&o, &mut p);
    Vigia::nuevo("ses_i", "T", "PM-x", 60, 30.0, 10.0, false).vigilar(
        &mut o,
        &mut p,
        Duration::from_secs(1),
    );
    assert_eq!(o.reanudado.len(), 1, "{:?}", o.reanudado);
    assert!(
        o.reanudado[0].contains("/bin/zsh -c while sleep 5")
            && o.reanudado[0].contains("cargo nextest -p relay-engine"),
        "{}",
        o.reanudado[0]
    );
    assert!(
        o.reanudados.contains("200:1000") && o.reanudados.contains("201:1000"),
        "{:?}",
        o.reanudados
    );
    assert_eq!(o.registro, vec!["reanudado 0", "reanudado 0"]);
}

/// Without background work the request ends as before: no resume, no line.
#[test]
fn a_turn_without_background_ends_as_before() {
    let mut o = Falso::default();
    let mut p = dormido(1_000);
    sincronizar(&o, &mut p);
    Vigia::nuevo("ses_g", "T", "PM-x", 60, 30.0, 10.0, false).vigilar(
        &mut o,
        &mut p,
        Duration::from_secs(1),
    );
    assert!(o.reanudado.is_empty());
    assert!(o.registro.is_empty());
}

/// A refused resume is not marked: the next watcher tries again.
#[test]
fn a_refused_resume_is_not_marked() {
    let mut o = Falso {
        fondo: vec![Fondo {
            clave: "300:1000".into(),
            comando: "cargo clippy".into(),
        }],
        rehusar: true,
        ..Falso::default()
    };
    let mut p = dormido(1_000);
    sincronizar(&o, &mut p);
    Vigia::nuevo("ses_h", "T", "PM-x", 60, 30.0, 10.0, false).vigilar(
        &mut o,
        &mut p,
        Duration::from_secs(1),
    );
    assert!(o.reanudado.is_empty());
    assert!(!o.reanudados.contains("300:1000"));
}
