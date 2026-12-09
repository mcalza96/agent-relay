//! The dev's watcher (RUST-91A-LANZADOR L3): ports `dev_drainer.Vigia`
//! without a drainer. `arrancar` writes the CLI output to a file, so the
//! watcher reads its size and the CLI pid: silence past `plazo_s` with no
//! running tool interrupts once; a tool running past `busy_min` is reported
//! once; after a cut the end of the CLI is a `[bloqueo]` for the PM. A plain
//! end is left to the sweep's finished-dev notice (same `.aviso-dev` dedup).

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
    /// Whether the owner's assistant is not the PO (the long-tool notice
    /// then goes to both).
    pub asistente_aparte: bool,
    callado: u64,
    cortado: Option<&'static str>,
    avisadas: BTreeSet<(String, i64)>,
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
    ) -> Self {
        Self {
            sid: sid.into(),
            ticket: ticket.into(),
            pm: pm.into(),
            plazo_s: plazo_s.max(1),
            busy_min,
            asistente_aparte,
            callado: 0,
            cortado: None,
            avisadas: BTreeSet::new(),
        }
    }

    fn minutos(&self) -> u64 {
        (self.callado * self.plazo_s + 30) / 60
    }

    /// One more quiet period.
    pub fn silencio(&mut self, o: &mut impl Ojos) {
        self.callado += 1;
        if self.cortado.is_some() {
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

    /// The CLI ended.
    pub fn eof(&mut self, o: &mut impl Ojos) {
        if self.cortado == Some("corte") {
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
