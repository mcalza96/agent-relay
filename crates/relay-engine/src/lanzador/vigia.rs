//! The dev's watcher (RUST-91A-LANZADOR L3): ports `dev_drainer.Vigia`
//! without a drainer. `arrancar` writes the CLI output to a file, so the
//! watcher reads its size and the CLI pid: silence past `plazo_s` with no
//! running tool interrupts once and reports a `[bloqueo]` for the PM at the
//! cut; a tool running past `busy_min` is reported once. A cut is verified:
//! if the CLI stays alive and quiet past `gracia_s`, the watcher terminates
//! the watched pid (the launcher's child) and logs `terminado`. `eof` never
//! repeats a cut already reported (one notice per fact).

use std::collections::BTreeSet;
use std::time::Duration;

/// Why an interrupt did not happen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoInterrumpe {
    NoSoportado,
    Fallo(String),
}

/// What the watcher observes and does, one method per effect.
pub trait Ojos {
    /// Bytes the CLI wrote so far.
    fn tamano(&self) -> u64;
    /// Whether the CLI process still runs.
    fn vivo(&self) -> bool;
    /// `None` without history (cannot tell: never cut); `Some(tool)` else.
    fn herramienta(&self) -> Option<Option<(String, i64)>>;
    fn interrumpir(&mut self) -> Result<(), NoInterrumpe>;
    /// Terminates the watched process (the launcher's child) when a cut had
    /// no effect: alive and quiet past the grace period.
    fn terminar(&mut self);
    fn avisar(&mut self, clase: &str, texto: &str);
    /// One line of `.vigilante-turnos.log`.
    fn registrar(&mut self, sin_s: u64, accion: &str, detalle: &str);
    fn ahora_ms(&self) -> i64;
    fn dormir(&mut self, d: Duration);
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
        }
    }

    fn minutos(&self) -> u64 {
        (self.callado * self.plazo_s + 30) / 60
    }

    /// One more quiet period.
    pub fn silencio(&mut self, o: &mut impl Ojos) {
        self.callado += 1;
        if self.cortado.is_some() {
            self.verificar_corte(o);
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
        let sin_s = self.callado * self.plazo_s;
        match o.interrumpir() {
            Ok(()) => {
                self.cortado = Some("corte");
                self.corte_ms = Some(o.ahora_ms());
                self.corte_tam = o.tamano();
                self.avisado_corte = true;
                o.avisar(
                    "tecnico",
                    &format!(
                        "[bloqueo] {} {}: turno dev sin salida {} min; el vigía lo interrumpió. Revisa la sesión o reasígnala; no hay reintento.",
                        self.ticket,
                        self.sid,
                        self.minutos()
                    ),
                );
                o.registrar(sin_s, "corte", "interrumpido por el vigía");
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
    fn verificar_corte(&mut self, o: &mut impl Ojos) {
        if self.cortado != Some("corte") || self.terminado {
            return;
        }
        let Some(corte_ms) = self.corte_ms else {
            return;
        };
        if !o.vivo() {
            return;
        }
        let tam = o.tamano();
        if tam != self.corte_tam {
            self.corte_tam = tam;
            self.corte_ms = Some(o.ahora_ms());
            return;
        }
        if o.ahora_ms() - corte_ms >= (self.gracia_s * 1000) as i64 {
            o.terminar();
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

    /// Watches until the CLI ends, checking every `paso`.
    pub fn vigilar(&mut self, o: &mut impl Ojos, paso: Duration) {
        let mut tamano = o.tamano();
        let mut desde = o.ahora_ms();
        while o.vivo() {
            o.dormir(paso);
            let ahora = o.tamano();
            if ahora != tamano {
                tamano = ahora;
                desde = o.ahora_ms();
            } else if o.ahora_ms() - desde >= (self.plazo_s * 1000) as i64 {
                self.silencio(o);
                desde = o.ahora_ms();
            }
        }
        self.eof(o);
    }
}
