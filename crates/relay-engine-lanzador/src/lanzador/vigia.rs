//! The dev's watcher (RUST-91A-LANZADOR L3): ports `dev_drainer.Vigia`
//! without a drainer. `arrancar` writes the CLI output to a file, so the
//! watcher reads its size and the CLI pid: silence only notices
//! (DEV-VIDA-INTENTO point 1): one notice per silence stretch past
//! `silencio_min`, and it never interrupts. The attempt fails only when its
//! process died, which the reaper and the sweep decide, not this watcher.
//! A live process of the dev's turn under its worktree also holds the
//! silence: it may be a build, a test run or a delivery, so the clock
//! restarts when it ends instead of noticing a turn that is only waiting.
//! A tool running past `busy_min` is reported once. Output growth starts a
//! new stretch (the notice may come once more).

use std::collections::BTreeSet;
use std::time::Duration;

use relay_core::entorno::Proceso;

/// What the watcher observes and does, one method per effect. Liveness is
/// not here: it rides the shared [`Proceso`] handle the caller passes next
/// to these eyes, so no watcher twin of the process owner grows.
pub trait Ojos {
    /// Bytes the CLI wrote so far.
    fn tamano(&self) -> u64;
    /// `None` without history (cannot tell: never notices); `Some(tool)` else.
    fn herramienta(&self) -> Option<Option<(String, i64)>>;
    /// Whether a live process of the dev's turn still runs outside
    /// `vigilado`'s tree: its silence is a wait on its own work (a build, a
    /// test run, a delivery), not a lost turn.
    fn proceso_vivo(&self, _vigilado: u32) -> bool {
        false
    }
    /// Work of the dev's own turn still alive after its CLI ended
    /// (DEV-NO-CIERRA-ESPERANDO), ordered. Empty when none, or when the
    /// platform cannot tell.
    fn fondo(&self, _vigilado: u32) -> Vec<Fondo> {
        Vec::new()
    }
    /// Resumes the watched session with `mensaje`; `true` when the harness
    /// took it. The adapter's only resume door.
    fn reanudar(&mut self, _mensaje: &str) -> bool {
        false
    }
    /// Whether this command was already resumed: once per command, also
    /// across watchers.
    fn ya_reanudado(&self, _clave: &str) -> bool {
        false
    }
    fn marcar_reanudado(&mut self, _clave: &str) {}
    fn avisar(&mut self, clase: &str, texto: &str);
    /// One line of `.vigilante-turnos.log`.
    fn registrar(&mut self, sin_s: u64, accion: &str, detalle: &str);
    fn ahora_ms(&self) -> i64;
    fn dormir(&mut self, d: Duration);
}

/// One command of the dev's own turn still alive after its CLI ended:
/// `clave` identifies it for the once-per-command mark, `comando` is what
/// the resume message names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fondo {
    pub clave: String,
    pub comando: String,
}

/// A watched foreign pid as an owned-style handle: the vigia never spawned
/// it, so dropping never kills. Liveness probes only: no OS code here, every
/// line delegates to the single process owner.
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
            // candado-detencion: acepta-sin-prueba: el dueño del proceso ya
            // pidió la detención; un árbol que sobrevive al SIGKILL no tiene
            // otra salida desde aquí.
            let _ = relay_core::proceso::terminar_arbol(pid);
        }
    }
}

/// The watcher of one dev.
pub struct Vigia {
    pub sid: String,
    pub ticket: String,
    pub pm: String,
    /// Silence step: one [`Vigia::silencio`] call per `plazo_s` without output.
    pub plazo_s: u64,
    /// Minutes a running tool may take before its one notice.
    pub busy_min: f64,
    /// Minutes of model silence before the one notice of the stretch.
    pub silencio_min: f64,
    /// Whether the owner's assistant is not the PO (the long-tool notice
    /// then goes to both).
    pub asistente_aparte: bool,
    callado: u64,
    avisadas: BTreeSet<(String, i64)>,
    /// The stretch already noticed: one notice per silence stretch.
    avisado_silencio: bool,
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
        silencio_min: f64,
        asistente_aparte: bool,
    ) -> Self {
        Self {
            sid: sid.into(),
            ticket: ticket.into(),
            pm: pm.into(),
            plazo_s: plazo_s.max(1),
            busy_min,
            silencio_min,
            asistente_aparte,
            callado: 0,
            avisadas: BTreeSet::new(),
            avisado_silencio: false,
            espera_proceso: false,
        }
    }

    /// One more quiet period. The watched process rides `p`: liveness is
    /// the shared handle, everything else `o`. Silence never interrupts:
    /// a dead process is the reaper's fact, not this watcher's.
    pub fn silencio(&mut self, o: &mut impl Ojos, p: &mut impl Proceso) {
        self.callado += 1;
        let Some(herramienta) = o.herramienta() else {
            return;
        };
        if let Some((tool, inicio)) = herramienta {
            // A running tool is activity, not model silence: the silence
            // clock starts again when it ends.
            self.callado = 0;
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
        if self.avisado_silencio || (sin_s as f64) < self.silencio_min * 60.0 {
            return;
        }
        self.avisado_silencio = true;
        o.avisar(
            "tecnico",
            &format!(
                "[aviso] {} {}: turno dev en silencio {} min; el proceso sigue vivo y el vigía no interrumpe.",
                self.ticket,
                self.sid,
                sin_s / 60
            ),
        );
        o.registrar(sin_s, "silencio", "aviso de silencio, sin corte");
    }

    /// Watches until the CLI ends, checking every `paso`. The fake clock of
    /// a double advances with the eyes: the live handle ignores `fijar_ahora`
    /// and the fake sleep ends exactly when the test says.
    pub fn vigilar(&mut self, o: &mut impl Ojos, p: &mut impl Proceso, paso: Duration) {
        let vigilado = p.pid();
        let mut tamano = o.tamano();
        let mut desde = o.ahora_ms();
        while p.viva() {
            o.dormir(paso);
            p.fijar_ahora(o.ahora_ms() as f64 / 1000.0);
            let ahora = o.tamano();
            if ahora != tamano {
                tamano = ahora;
                desde = o.ahora_ms();
                // New output, new stretch: the notice may come once more.
                self.callado = 0;
                self.avisado_silencio = false;
            } else if o.ahora_ms() - desde >= (self.plazo_s * 1000) as i64 {
                self.silencio(o, p);
                desde = o.ahora_ms();
            }
        }
        self.tras_fin(o, vigilado);
    }

    /// After the CLI ended (DEV-NO-CIERRA-ESPERANDO): a turn that left its
    /// own commands running in the background is not finished. The launcher
    /// cannot carry their output (the harness owns it), so it resumes the
    /// same session once, naming every command: the session lives again to
    /// receive the results and deliver. A command already resumed, by this
    /// watcher or an earlier one, never repeats. Without background work
    /// nothing changes: the request ends as before.
    pub fn tras_fin(&mut self, o: &mut impl Ojos, vigilado: u32) {
        let pendientes: Vec<Fondo> = o
            .fondo(vigilado)
            .into_iter()
            .filter(|fondo| !o.ya_reanudado(&fondo.clave))
            .collect();
        if pendientes.is_empty() {
            return;
        }
        let comandos: Vec<&str> = pendientes
            .iter()
            .map(|fondo| fondo.comando.as_str())
            .collect();
        let texto = format!(
            "[reanudar] Tu turno terminó con trabajo en segundo plano vivo: {}. \
             No cierres el turno esperándolo: su resultado llega a esta sesión al \
             terminar. Si lo necesitas ahora, córrelo en primer plano. Cuando lo \
             tengas, entrega con dev_worktree entregar o escribe [bloqueo] a tu PM.",
            comandos.join("; ")
        );
        if o.reanudar(&texto) {
            for fondo in &pendientes {
                o.marcar_reanudado(&fondo.clave);
                o.registrar(0, "reanudado", &fondo.comando);
            }
        }
    }
}
