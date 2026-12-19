//! The dev's watcher (RUST-91A-LANZADOR L3): ports `dev_drainer.Vigia`
//! without a drainer. `arrancar` writes the CLI output to a file, so the
//! watcher reads its size and the CLI pid: silence past `plazo_s` with no
//! running tool interrupts once and, when the harness can resume, hands the
//! same session a short continue message before reporting anything; a retry
//! that goes silent too is reported as a `[bloqueo]` for the PM, once. A
//! live process of the dev's turn under its worktree also holds the
//! silence: it may be a build, a test run or a delivery, so the clock
//! restarts when it ends instead of cutting a turn that is only waiting.
//! A tool running past `busy_min` is reported once. A cut is verified: if the
//! CLI stays alive and quiet past `gracia_s`, the watcher terminates the
//! watched pid (the launcher's child) and logs `terminado`. `eof` never
//! repeats a cut already reported (one notice per fact).

use std::collections::BTreeSet;
use std::time::Duration;

use relay_core::entorno::Proceso;

/// Why an interrupt did not happen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoInterrumpe {
    NoSoportado,
    Fallo(String),
}

/// What the watcher observes and does, one method per effect. Liveness and
/// the kill are not here: they ride the shared [`Proceso`] handle the caller
/// passes next to these eyes, so no watcher twin of the process owner grows.
pub trait Ojos {
    /// Bytes the CLI wrote so far.
    fn tamano(&self) -> u64;
    /// `None` without history (cannot tell: never cut); `Some(tool)` else.
    fn herramienta(&self) -> Option<Option<(String, i64)>>;
    fn interrumpir(&mut self) -> Result<(), NoInterrumpe>;
    /// Hands the cut session a short continue message so it keeps its
    /// history. `false` when the harness cannot resume: the watcher then
    /// reports the cut as before.
    fn reanudar(&mut self) -> bool {
        false
    }
    /// Whether a live process of the dev's turn still runs outside
    /// `vigilado`'s tree: its silence is a wait on its own work (a build, a
    /// test run, a delivery), not a lost turn.
    fn proceso_vivo(&self, _vigilado: u32) -> bool {
        false
    }
    fn avisar(&mut self, clase: &str, texto: &str);
    /// One line of `.vigilante-turnos.log`.
    fn registrar(&mut self, sin_s: u64, accion: &str, detalle: &str);
    fn ahora_ms(&self) -> i64;
    fn dormir(&mut self, d: Duration);
}

/// A watched foreign pid as an owned-style handle: the vigia never spawned
/// it, so dropping never kills. Liveness probes, the tree kill ends it.
/// No OS code here: every line delegates to the single process owner.
pub struct Vigilado {
    pid: u64,
}

impl Vigilado {
    /// Watches `pid`: the launcher's child the vigia follows until it ends.
    #[must_use]
    pub fn nuevo(pid: u64) -> Self {
        Self { pid }
    }
}

impl Proceso for Vigilado {
    fn pid(&self) -> u32 {
        u32::try_from(self.pid).unwrap_or(0)
    }
    fn viva(&self) -> bool {
        relay_core::proceso::viva_u64(self.pid)
    }
    fn matar(&mut self) {
        if let Ok(pid) = i32::try_from(self.pid) {
            // candado-detencion: acepta-sin-prueba: el vigía ya cortó el plazo;
            // un árbol que sobrevive al SIGKILL no tiene otra salida desde aquí.
            let _ = relay_core::proceso::terminar_arbol(pid);
        }
    }
}

/// The watcher of one dev.
pub struct Vigia {
    pub sid: String,
    pub ticket: String,
    pub pm: String,
    pub plazo_s: u64,
    pub busy_min: f64,
    /// Grace after a cut before terminating a still-alive, still-quiet CLI.
    pub gracia_s: u64,
    /// Whether the owner's assistant is not the PO (the long-tool notice
    /// then goes to both).
    pub asistente_aparte: bool,
    callado: u64,
    cortado: Option<&'static str>,
    avisadas: BTreeSet<(String, i64)>,
    corte_ms: Option<i64>,
    corte_tam: u64,
    terminado: bool,
    avisado_corte: bool,
    /// A cut was already handed back to the session: never resume twice.
    reintentado: bool,
    /// The last silence was held by a live dev process: the first quiet
    /// tick after it ends restarts the clock instead of counting.
    espera_proceso: bool,
}

impl Vigia {
    #[must_use]
    pub fn nuevo(
        sid: &str,
        ticket: &str,
        pm: &str,
        plazo_s: u64,
        busy_min: f64,
        asistente_aparte: bool,
        gracia_s: u64,
    ) -> Self {
        Self {
            sid: sid.into(),
            ticket: ticket.into(),
            pm: pm.into(),
            plazo_s: plazo_s.max(1),
            busy_min,
            gracia_s,
            asistente_aparte,
            callado: 0,
            cortado: None,
            avisadas: BTreeSet::new(),
            corte_ms: None,
            corte_tam: 0,
            terminado: false,
            avisado_corte: false,
            reintentado: false,
            espera_proceso: false,
        }
    }

    fn minutos(&self) -> u64 {
        (self.callado * self.plazo_s + 30) / 60
    }

    /// One more quiet period. The watched process rides `p`: liveness and
    /// the grace-period kill are the shared handle, everything else `o`.
    pub fn silencio(&mut self, o: &mut impl Ojos, p: &mut impl Proceso) {
        self.callado += 1;
        if self.cortado.is_some() {
            self.verificar_corte(o, p);
            return;
        }
        let Some(herramienta) = o.herramienta() else {
            return;
        };
        if let Some((tool, inicio)) = herramienta {
            let mins = (o.ahora_ms() - inicio) as f64 / 60_000.0;
            if mins >= self.busy_min && self.avisadas.insert((tool.clone(), inicio)) {
                let texto = format!(
                    "[bloqueo] {} ({}): tool {tool} en running hace {mins:.0} min (>{} min), el turno sigue busy. No se aborta: revisa la sesión.",
                    self.sid, self.pm, self.busy_min
                );
                o.avisar("decision", &texto);
                if self.asistente_aparte {
                    o.avisar("al-dueno", &texto);
                }
            }
            return;
        }
        if o.proceso_vivo(p.pid()) {
            self.espera_proceso = true;
            self.callado = 0;
            return;
        }
        if self.espera_proceso {
            // The process ended: its wait is not the dev's silence, so the
            // clock runs again from here, not from the last message.
            self.espera_proceso = false;
            self.callado = 0;
            return;
        }
        let sin_s = self.callado * self.plazo_s;
        match o.interrumpir() {
            Ok(()) => {
                // One resume of the same session before any block: the retry
                // keeps the dev's reads and context. A harness that cannot
                // resume falls through to the notice, as before.
                if !self.reintentado && o.reanudar() {
                    self.reintentado = true;
                    o.registrar(sin_s, "reintento", "sesión reanudada tras el corte");
                    return;
                }
                self.cortado = Some("corte");
                self.corte_ms = Some(o.ahora_ms());
                self.corte_tam = o.tamano();
                self.avisado_corte = true;
                let cola = if self.reintentado {
                    "ya hubo un reintento"
                } else {
                    "no hay reintento"
                };
                o.avisar(
                    "tecnico",
                    &format!(
                        "[bloqueo] {} {}: turno dev sin salida {} min; el vigía lo interrumpió. Revisa la sesión o reasígnala; {cola}.",
                        self.ticket,
                        self.sid,
                        self.minutos()
                    ),
                );
                o.registrar(
                    sin_s,
                    "corte",
                    if self.reintentado {
                        "interrumpido tras el reintento"
                    } else {
                        "interrumpido por el vigía"
                    },
                );
            }
            Err(NoInterrumpe::NoSoportado) => {
                self.cortado = Some("sin soporte");
                o.avisar(
                    "tecnico",
                    &format!(
                        "[bloqueo] {}: turno dev sin salida ({} min) y este harness no soporta interrumpir. Revisa la sesión o reasígnala.",
                        self.sid,
                        self.minutos()
                    ),
                );
                o.registrar(sin_s, "bloqueo", "sin soporte interrumpir, avisado");
            }
            Err(NoInterrumpe::Fallo(_)) => {}
        }
    }

    /// After a cut: if the CLI is still alive and the output still quiet
    /// past the grace period, terminate the watched process, once.
    fn verificar_corte(&mut self, o: &mut impl Ojos, p: &mut impl Proceso) {
        if self.cortado != Some("corte") || self.terminado {
            return;
        }
        let Some(corte_ms) = self.corte_ms else {
            return;
        };
        if !p.viva() {
            return;
        }
        let tam = o.tamano();
        if tam != self.corte_tam {
            self.corte_tam = tam;
            self.corte_ms = Some(o.ahora_ms());
            return;
        }
        if o.ahora_ms() - corte_ms >= (self.gracia_s * 1000) as i64 {
            p.matar();
            self.terminado = true;
            o.registrar(
                self.callado * self.plazo_s,
                "terminado",
                "corte sin efecto: proceso vivo y salida quieta tras la gracia",
            );
        }
    }

    /// The CLI ended. A cut already reported at cut time is not repeated
    /// (one notice per fact).
    pub fn eof(&mut self, o: &mut impl Ojos) {
        if self.cortado == Some("corte") && !self.avisado_corte {
            o.avisar(
                "tecnico",
                &format!(
                    "[bloqueo] {} {}: turno dev sin salida {} min; el vigía lo interrumpió y el CLI terminó. Revisa la sesión o reasígnala; no hay reintento.",
                    self.ticket,
                    self.sid,
                    self.minutos()
                ),
            );
            o.registrar(self.callado * self.plazo_s, "bloqueo", "EOF tras el corte");
        }
    }

    /// Watches until the CLI ends, checking every `paso`. The fake clock of
    /// a double advances with the eyes: the live handle ignores `fijar_ahora`
    /// and the fake sleep ends exactly when the test says.
    pub fn vigilar(&mut self, o: &mut impl Ojos, p: &mut impl Proceso, paso: Duration) {
        let mut tamano = o.tamano();
        let mut desde = o.ahora_ms();
        while p.viva() {
            o.dormir(paso);
            p.fijar_ahora(o.ahora_ms() as f64 / 1000.0);
            let ahora = o.tamano();
            if ahora != tamano {
                tamano = ahora;
                desde = o.ahora_ms();
            } else if o.ahora_ms() - desde >= (self.plazo_s * 1000) as i64 {
                self.silencio(o, p);
                desde = o.ahora_ms();
            }
        }
        self.eof(o);
    }
}
