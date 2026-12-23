//! The dev watcher without a drainer (RUST-91A-LANZADOR L3). Liveness rides
//! the shared fake child; the rest stays on the eyes double. Silence on an
//! open turn only notices (DEV-VIDA-INTENTO point 1): it never interrupts
//! nor kills. Silence on a closed turn wakes the same session once per
//! stretch; a second one, or a refused wake, raises one `[bloqueo]`.

use relay_core::entorno::Proceso;
use relay_core::testkit::FakeProcess;
use relay_engine_lanzador::lanzador::vigia::{Fondo, Ojos, Vigia};
use std::cell::Cell;
use std::collections::BTreeSet;
use std::rc::Rc;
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
    /// The store sees the session's turn closed (`inactiva`).
    cerrado: bool,
    /// Last store activity (epoch ms) of the session, when observable.
    actividad: Option<i64>,
    /// Newest tool use in the store (epoch ms of its `tool` part), when
    /// observable: after a wake only a tool newer than the wake is the
    /// dev moving again.
    ultimo_tool: Option<i64>,
    /// When > 0 and the clock reaches it, a tool part lands in the store:
    /// the wake-resumed dev ran a tool in the service.
    tool_en: i64,
    /// When > 0 and the clock reaches it, the pedido stops waiting.
    cierra_pedido_en: i64,
    /// Whether the watched CLI still ran, shared with its process fake:
    /// what `reanudar` saw is recorded in `vivo_al_reanudar`.
    cli_vivo: Rc<Cell<bool>>,
    vivo_al_reanudar: Vec<bool>,
    /// The pedido no longer waits (delivered, stopped, lens done).
    pedido_ya_cerrado: bool,
    /// When > 0, `pedido_cerrado` answers true from that call on: the
    /// pedido stops waiting mid-silence (delivered and relaunched with
    /// another session) between the watcher's own readings.
    pedido_cierra_en_llamada: u32,
    pedido_cerrado_llamadas: Cell<u32>,
    /// The dev's last text, for the `[bloqueo]`.
    texto_dev: String,
    pedido_id: String,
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
    fn turno_cerrado(&self) -> bool {
        self.cerrado
    }
    fn actividad(&self) -> Option<i64> {
        self.actividad
    }
    fn ultima_herramienta(&self) -> Option<i64> {
        self.ultimo_tool
    }
    fn pedido_cerrado(&self) -> bool {
        let llamada = self.pedido_cerrado_llamadas.get() + 1;
        self.pedido_cerrado_llamadas.set(llamada);
        self.pedido_ya_cerrado
            || (self.pedido_cierra_en_llamada > 0 && llamada >= self.pedido_cierra_en_llamada)
    }
    fn ultimo_texto(&self) -> String {
        self.texto_dev.clone()
    }
    fn pedido(&self) -> String {
        self.pedido_id.clone()
    }
    fn fondo(&self, _vigilado: u32) -> Vec<Fondo> {
        self.fondo.clone()
    }
    fn reanudar(&mut self, mensaje: &str) -> bool {
        self.vivo_al_reanudar.push(self.cli_vivo.get());
        if self.rehusar {
            return false;
        }
        self.reanudado.push(mensaje.to_string());
        // As in production, the wake message itself lands in the store
        // (`session_message`): the session activity rises by the wake.
        self.actividad = Some(
            self.actividad
                .unwrap_or(0)
                .max(self.reloj)
                .saturating_add(1),
        );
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
        if self.tool_en > 0 && self.reloj >= self.tool_en {
            self.ultimo_tool = Some(999_000);
            self.tool_en = 0;
        }
        if self.cierra_pedido_en > 0 && self.reloj >= self.cierra_pedido_en {
            self.pedido_ya_cerrado = true;
            self.cierra_pedido_en = 0;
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

/// Watched CLI whose liveness the eyes share (`cli_vivo`): `matar` ends it
/// unless `mata` is false (the CLI that does not end). `intentos` counts
/// the close requests.
struct ProcesoFalso {
    vivo: Rc<Cell<bool>>,
    mata: bool,
    intentos: Cell<u32>,
}

impl Proceso for ProcesoFalso {
    fn pid(&self) -> u32 {
        7
    }
    fn viva(&self) -> bool {
        self.vivo.get()
    }
    fn matar(&mut self) {
        self.intentos.set(self.intentos.get() + 1);
        if self.mata {
            self.vivo.set(false);
        }
    }
}

/// `(vivo, proceso)`: a watched CLI still running, sharing the eyes' cell.
fn cli_vigilado(mata: bool) -> (Rc<Cell<bool>>, ProcesoFalso) {
    let vivo = Rc::new(Cell::new(true));
    (
        vivo.clone(),
        ProcesoFalso {
            vivo,
            mata,
            intentos: Cell::new(0),
        },
    )
}

#[test]
fn output_never_notices() {
    let mut o = Falso {
        escribe_hasta: i64::MAX,
        pedido_ya_cerrado: true,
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
        pedido_ya_cerrado: true,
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
        pedido_ya_cerrado: true,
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

/// Without background work and with the pedido no longer waiting
/// (delivered, closed or stopped on purpose) the request ends as
/// before: no resume, no line (DEV-CAIDO-SE-REANUDA point 1).
#[test]
fn a_turn_without_background_ends_as_before() {
    let mut o = Falso {
        pedido_ya_cerrado: true,
        ..Falso::default()
    };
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

/// DEV-CAIDO-SE-REANUDA point 1: a process that ends with no background
/// work while the pedido still waits is a cut turn, not a finish: the
/// same session resumes once (the CLI is already dead, so no second
/// process attends it), the message names the cut, the worktree and
/// delivering, and the once-per-session mark keeps a second watcher
/// from resuming again.
#[test]
fn a_cut_turn_without_background_resumes_the_session_once() {
    let mut o = Falso::default();
    let mut p = dormido(1_000);
    sincronizar(&o, &mut p);
    Vigia::nuevo("ses_corte", "T", "PM-x", 60, 30.0, 10.0, false).vigilar(
        &mut o,
        &mut p,
        Duration::from_secs(1),
    );
    assert_eq!(o.reanudado.len(), 1, "{:?}", o.reanudado);
    assert!(
        o.reanudado[0].contains("se cortó")
            && o.reanudado[0].contains("worktree")
            && o.reanudado[0].contains("entregar"),
        "{}",
        o.reanudado[0]
    );
    assert_eq!(o.vivo_al_reanudar.len(), 1, "una sola reanudación");
    assert!(
        o.reanudados.contains("corte:ses_corte"),
        "{:?}",
        o.reanudados
    );
    // Accepted, not refused: the stamp names the resume instant so the
    // sweep grants the queue-before-busy margin instead of landing Caido.
    assert!(
        o.reanudados
            .iter()
            .any(|clave| clave.starts_with("corte-aceptada:ses_corte:")),
        "{:?}",
        o.reanudados
    );
    assert_eq!(o.registro, vec!["reanudado 0"]);
    // A second watcher over the same cut session: the mark holds it to once.
    let mut p2 = dormido(1_000);
    sincronizar(&o, &mut p2);
    Vigia::nuevo("ses_corte", "T", "PM-x", 60, 30.0, 10.0, false).vigilar(
        &mut o,
        &mut p2,
        Duration::from_secs(1),
    );
    assert_eq!(o.reanudado.len(), 1);
    assert_eq!(o.vivo_al_reanudar.len(), 1);
}

/// DEV-CAIDO-SE-REANUDA points 2-3: a harness-refused cut resume is
/// marked anyway — it is the session's one resume, spent — so no later
/// watcher retries it; the sweep reads the mark and lands `Caido` in
/// that same pass (see `stuck`).
#[test]
fn a_refused_cut_resume_marks_the_session_and_never_retries() {
    let mut o = Falso {
        rehusar: true,
        ..Falso::default()
    };
    let mut p = dormido(1_000);
    sincronizar(&o, &mut p);
    Vigia::nuevo("ses_rechazo", "T", "PM-x", 60, 30.0, 10.0, false).vigilar(
        &mut o,
        &mut p,
        Duration::from_secs(1),
    );
    assert!(o.reanudado.is_empty());
    assert_eq!(
        o.vivo_al_reanudar.len(),
        1,
        "un solo intento: {:?}",
        o.vivo_al_reanudar
    );
    assert!(
        o.reanudados.contains("corte:ses_rechazo"),
        "{:?}",
        o.reanudados
    );
    // Refused, not accepted: no stamp, so the sweep reads it spent at once.
    assert!(
        !o.reanudados
            .iter()
            .any(|clave| clave.starts_with("corte-aceptada:ses_rechazo:")),
        "{:?}",
        o.reanudados
    );
    assert_eq!(o.registro, vec!["reanudado-rechazado 0"]);
    let mut p2 = dormido(1_000);
    sincronizar(&o, &mut p2);
    Vigia::nuevo("ses_rechazo", "T", "PM-x", 60, 30.0, 10.0, false).vigilar(
        &mut o,
        &mut p2,
        Duration::from_secs(1),
    );
    assert_eq!(o.vivo_al_reanudar.len(), 1, "sin reintento tras el rechazo");
}

/// DEV-CAIDO-SE-REANUDA review: a dev that closed its turn with
/// `[bloqueo]` in its last text stopped on purpose, it was not cut: the
/// watcher neither resumes nor marks it, and the pre-existing path
/// stands (nothing happens).
#[test]
fn a_dev_that_closed_with_bloqueo_is_neither_resumed_nor_marked() {
    let mut o = Falso {
        texto_dev: "me falta el token de la API [bloqueo]".into(),
        ..Falso::default()
    };
    let mut p = dormido(1_000);
    sincronizar(&o, &mut p);
    Vigia::nuevo("ses_bloqueo", "T", "PM-x", 60, 30.0, 10.0, false).vigilar(
        &mut o,
        &mut p,
        Duration::from_secs(1),
    );
    assert!(o.reanudado.is_empty(), "{:?}", o.reanudado);
    assert!(o.vivo_al_reanudar.is_empty(), "sin intento de reanudación");
    assert!(o.reanudados.is_empty(), "{:?}", o.reanudados);
    assert!(o.registro.is_empty(), "{:?}", o.registro);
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

/// A closed turn (store `inactiva`), no tool, no live work and the plazo
/// met: the watcher ends the watched CLI first (its own server attends
/// the session too) and only then wakes that same session once, through
/// the same `reanudar` door, telling it to read its background output
/// and go on. The wake message lands in the store like in production
/// (`reanudar` raises the activity), but that rise is not progress: a
/// second equal silence after the wake raises one `[bloqueo]` naming the
/// pedido and the dev's last text, and never repeats.
#[test]
fn closed_turn_silence_wakes_once_then_blocks_once() {
    let (vivo, mut p) = cli_vigilado(true);
    let mut o = Falso {
        cerrado: true,
        cli_vivo: vivo,
        actividad: Some(1_000),
        texto_dev: "el clippy ya terminó, espero el aviso".into(),
        pedido_id: "DEV-PRUEBA--20261222000000-9".into(),
        ..Falso::default()
    };
    let mut v = Vigia::nuevo("ses_j", "T", "PM-x", 60, 30.0, 1.0, false);
    v.silencio(&mut o, &mut p);
    assert_eq!(p.intentos.get(), 1, "se pidió el cierre del CLI una vez");
    assert_eq!(
        o.vivo_al_reanudar,
        vec![false],
        "el CLI terminó antes de reanudar: {:?}",
        o.vivo_al_reanudar
    );
    assert_eq!(o.reanudado.len(), 1, "{:?}", o.reanudado);
    assert!(
        o.reanudado[0].contains("Lee la salida"),
        "{}",
        o.reanudado[0]
    );
    assert!(o.avisos.is_empty(), "el despertar no avisa: {:?}", o.avisos);
    assert_eq!(o.registro, vec!["despertado 60"]);
    assert_eq!(
        o.actividad,
        Some(1_001),
        "el mensaje de despertar subió la actividad del store, como en producción"
    );
    // Otro silencio igual, sin que el dev use una herramienta: la subida
    // por el propio despertar no reinicia el tramo; un solo bloqueo.
    v.silencio(&mut o, &mut p);
    assert_eq!(o.reanudado.len(), 1, "no se despierta dos veces seguidas");
    assert_eq!(o.avisos.len(), 1, "{:?}", o.avisos);
    assert!(
        o.avisos[0].starts_with("decision: [bloqueo]"),
        "{:?}",
        o.avisos
    );
    assert!(
        o.textos[0].contains("DEV-PRUEBA--20261222000000-9")
            && o.textos[0].contains("el clippy ya terminó, espero el aviso"),
        "el bloqueo nombra el pedido y el último texto: {}",
        o.textos[0]
    );
    // El bloqueo es uno solo por tramo.
    v.silencio(&mut o, &mut p);
    v.silencio(&mut o, &mut p);
    assert_eq!(o.avisos.len(), 1);
    assert_eq!(o.reanudado.len(), 1);
}

/// If the harness cannot resume the closed-turn session, the one
/// `[bloqueo]` goes out at once instead of the wake; the CLI was still
/// ended first.
#[test]
fn a_refused_wake_of_a_closed_turn_blocks_once() {
    let (vivo, mut p) = cli_vigilado(true);
    let mut o = Falso {
        cerrado: true,
        cli_vivo: vivo,
        rehusar: true,
        texto_dev: "esperando el aviso del harness".into(),
        pedido_id: "DEV-PRUEBA--20261222000000-9".into(),
        ..Falso::default()
    };
    let mut v = Vigia::nuevo("ses_k", "T", "PM-x", 60, 30.0, 1.0, false);
    v.silencio(&mut o, &mut p);
    v.silencio(&mut o, &mut p);
    assert_eq!(
        o.vivo_al_reanudar,
        vec![false],
        "el CLI terminó antes del intento de reanudar: {:?}",
        o.vivo_al_reanudar
    );
    assert!(o.reanudado.is_empty());
    assert_eq!(o.avisos.len(), 1, "{:?}", o.avisos);
    assert!(
        o.textos[0].contains("[bloqueo]")
            && o.textos[0].contains("DEV-PRUEBA--20261222000000-9")
            && o.textos[0].contains("esperando el aviso del harness")
            && o.textos[0].contains("no pudo reanudar"),
        "{}",
        o.textos[0]
    );
}

/// A watched CLI that does not end when asked: the session is never
/// woken around it (two servers could each open a turn), and the one
/// `[bloqueo]` goes out instead.
#[test]
fn a_cli_that_does_not_end_is_not_woken_and_blocks_once() {
    let (vivo, mut p) = cli_vigilado(false);
    let mut o = Falso {
        cerrado: true,
        cli_vivo: vivo,
        texto_dev: "esperando el aviso que nunca llegó".into(),
        pedido_id: "DEV-PRUEBA--20261222000000-9".into(),
        ..Falso::default()
    };
    let mut v = Vigia::nuevo("ses_p", "T", "PM-x", 60, 30.0, 1.0, false);
    v.silencio(&mut o, &mut p);
    v.silencio(&mut o, &mut p);
    assert_eq!(p.intentos.get(), 1, "un solo intento de cierre por tramo");
    assert!(
        o.vivo_al_reanudar.is_empty() && o.reanudado.is_empty(),
        "sin fin del CLI no hay reanudar: {:?}",
        o.vivo_al_reanudar
    );
    assert_eq!(o.avisos.len(), 1, "{:?}", o.avisos);
    assert!(
        o.textos[0].contains("[bloqueo]")
            && o.textos[0].contains("DEV-PRUEBA--20261222000000-9")
            && o.textos[0].contains("no terminó"),
        "{}",
        o.textos[0]
    );
}

/// After the wake the turn runs in the service, beyond the dead CLI's
/// output file: only a tool part after the wake is progress there. The
/// dev retakes and uses a tool at 70 s (a `tool` part newer than the
/// wake; the wake's own activity rise does not count): the stretch
/// restarts, no `[bloqueo]`, and a later silence wakes it once more.
/// Driven through `vigilar`: awake at 60 s, tool use at 70 s starts a
/// new stretch, awake again at 180 s, and the pedido closing at 200 s
/// ends the watch.
#[test]
fn a_dev_that_uses_a_tool_after_waking_may_be_woken_again() {
    let (vivo, mut p) = cli_vigilado(true);
    let mut o = Falso {
        cerrado: true,
        cli_vivo: vivo,
        actividad: Some(1_000),
        ultimo_tool: Some(500),
        tool_en: 70_000,
        cierra_pedido_en: 200_000,
        ..Falso::default()
    };
    Vigia::nuevo("ses_l", "T", "PM-x", 60, 30.0, 1.0, false).vigilar(
        &mut o,
        &mut p,
        Duration::from_secs(1),
    );
    assert_eq!(o.reanudado.len(), 2, "{:?}", o.reanudado);
    assert_eq!(
        p.intentos.get(),
        1,
        "dos despertares, un solo cierre: el pid muerto pudo reutilizarse"
    );
    assert_eq!(
        o.vivo_al_reanudar,
        vec![false, false],
        "cada despertar termina el CLI antes de reanudar: {:?}",
        o.vivo_al_reanudar
    );
    assert!(o.avisos.is_empty(), "{:?}", o.avisos);
    assert_eq!(
        o.registro,
        vec!["despertado 60", "despertado 60"],
        "{:?}",
        o.registro
    );
}

/// A closed turn with the dev's own `cargo` alive is only waiting: no
/// wake, however long the silence.
#[test]
fn a_closed_turn_with_live_dev_work_is_not_woken() {
    let mut o = Falso {
        cerrado: true,
        proceso: true,
        ..Falso::default()
    };
    let mut p = dormido(i64::MAX / 1000);
    sincronizar(&o, &mut p);
    let mut v = Vigia::nuevo("ses_m", "T", "PM-x", 60, 30.0, 1.0, false);
    v.silencio(&mut o, &mut p);
    v.silencio(&mut o, &mut p);
    assert!(o.reanudado.is_empty() && o.avisos.is_empty());
}

/// An open turn (the model is generating, store not `inactiva`) is never
/// woken: the silence only lands in the watcher log, once per stretch.
#[test]
fn an_open_turn_is_never_woken() {
    let mut o = Falso::default();
    let mut p = dormido(i64::MAX / 1000);
    sincronizar(&o, &mut p);
    let mut v = Vigia::nuevo("ses_n", "T", "PM-x", 60, 30.0, 1.0, false);
    v.silencio(&mut o, &mut p);
    v.silencio(&mut o, &mut p);
    assert!(o.reanudado.is_empty() && o.avisos.is_empty());
    assert_eq!(o.registro, vec!["silencio 60"]);
}

/// A pedido already delivered or stopped, or a lens whose verdict is
/// written, is never woken even with the turn closed.
#[test]
fn a_closed_pedido_is_never_woken() {
    let mut o = Falso {
        cerrado: true,
        pedido_ya_cerrado: true,
        ..Falso::default()
    };
    let mut p = dormido(i64::MAX / 1000);
    sincronizar(&o, &mut p);
    let mut v = Vigia::nuevo("ses_o", "T", "PM-x", 60, 30.0, 1.0, false);
    v.silencio(&mut o, &mut p);
    v.silencio(&mut o, &mut p);
    assert!(o.reanudado.is_empty() && o.avisos.is_empty());
    assert_eq!(o.registro, vec!["silencio 60"]);
}

/// Two wakes in two stretches close the watched CLI once: the first
/// wake already ended it, and a dead pid may have been reused, so the
/// second wake never asks again — it resumes the session directly.
#[test]
fn two_wakes_close_the_cli_once() {
    let (vivo, mut p) = cli_vigilado(true);
    let mut o = Falso {
        cerrado: true,
        cli_vivo: vivo,
        actividad: Some(1_000),
        ultimo_tool: Some(500),
        ..Falso::default()
    };
    let mut v = Vigia::nuevo("ses_q", "T", "PM-x", 60, 30.0, 1.0, false);
    v.silencio(&mut o, &mut p);
    assert_eq!(p.intentos.get(), 1, "el primer despertar cierra el CLI");
    assert_eq!(o.reanudado.len(), 1, "{:?}", o.reanudado);
    // The dev retakes and uses a tool after the wake: a new stretch.
    o.ultimo_tool = Some(999_000);
    v.silencio(&mut o, &mut p);
    v.silencio(&mut o, &mut p);
    assert_eq!(o.reanudado.len(), 2, "{:?}", o.reanudado);
    assert_eq!(
        p.intentos.get(),
        1,
        "un solo cierre para los dos despertares: {:?}",
        o.vivo_al_reanudar
    );
    assert!(o.avisos.is_empty(), "{:?}", o.avisos);
}

/// The pedido stops waiting on this watcher mid-silence (delivered,
/// returned and relaunched with another session before the next
/// plazo): checked right before ending the CLI and right before
/// resuming, the old session is neither killed for, woken nor
/// notified — zero wakes, zero avisos.
#[test]
fn a_pedido_relaunched_mid_silence_is_not_woken_or_notified() {
    // Stops waiting at the reading right before ending the CLI.
    let (vivo, mut p) = cli_vigilado(true);
    let mut o = Falso {
        cerrado: true,
        cli_vivo: vivo.clone(),
        pedido_cierra_en_llamada: 2,
        ..Falso::default()
    };
    let mut v = Vigia::nuevo("ses_r", "T", "PM-x", 60, 30.0, 1.0, false);
    v.silencio(&mut o, &mut p);
    assert_eq!(p.intentos.get(), 0, "sin cierre del CLI: ya no espera");
    assert!(vivo.get(), "el CLI ni siquiera se pidió cerrar");
    assert!(
        o.reanudado.is_empty() && o.vivo_al_reanudar.is_empty() && o.avisos.is_empty(),
        "cero despertares y cero avisos: {:?} {:?}",
        o.reanudado,
        o.avisos
    );
    // Stops waiting at the reading right before resuming.
    let (vivo, mut p) = cli_vigilado(true);
    let mut o = Falso {
        cerrado: true,
        cli_vivo: vivo,
        pedido_cierra_en_llamada: 3,
        ..Falso::default()
    };
    let mut v = Vigia::nuevo("ses_s", "T", "PM-x", 60, 30.0, 1.0, false);
    v.silencio(&mut o, &mut p);
    assert_eq!(p.intentos.get(), 1, "el CLI ya se había cerrado");
    assert!(
        o.reanudado.is_empty() && o.vivo_al_reanudar.is_empty() && o.avisos.is_empty(),
        "cero despertares y cero avisos: {:?} {:?}",
        o.reanudado,
        o.avisos
    );
}
