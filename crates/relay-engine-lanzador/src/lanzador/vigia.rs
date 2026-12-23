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
//!
//! A dev whose turn already closed — the store sees its session inactive,
//! no tool running, no live work of its own, its pedido not delivered or
//! stopped — and who then stays silent past `silencio_min` is most likely
//! waiting on a harness notice that never arrived: the watcher first ends
//! the watched CLI through the shared process owner and proves it ended
//! (its own standalone server would otherwise attend the same session a
//! second time), and only then wakes that same session once per stretch
//! through the same `reanudar` door [`Vigia::tras_fin`] uses. A CLI that
//! does not end is never woken around: one `[bloqueo]`. After the wake the
//! turn runs in the shared service, beyond the dead CLI's output file, so
//! the stretch restarts there only when the dev uses a tool after the
//! wake (a later `tool` part in the store): the wake message itself, a
//! user or synthetic message, or loose model text is not progress. The
//! watcher stays with the session until the pedido closes or the one
//! `[bloqueo]` goes out. A second equal silence after the
//! wake, or a wake the harness refuses, raises that one `[bloqueo]` to
//! the supervisor naming the pedido and the dev's last text. A turn still
//! open (the model is generating) is never woken: there the silence is
//! not a lost wake.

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
    /// Whether the store sees this session's turn closed (`inactiva`: the
    /// last turn ended and the model is not generating). `false` when the
    /// turn is still open, or the store cannot answer: an open turn is
    /// never woken.
    fn turno_cerrado(&self) -> bool {
        false
    }
    /// Last store activity of the session (epoch ms): what a wake-resumed
    /// turn writes while it runs in the shared service, where the watched
    /// CLI's output file never grows. `None` when the store cannot tell.
    fn actividad(&self) -> Option<i64> {
        None
    }
    /// Epoch ms of the session's newest tool use in the store (a `tool`
    /// part): after a wake, only a tool part newer than the wake restarts
    /// the stretch. `None` when the store has none or cannot be read.
    fn ultima_herramienta(&self) -> Option<i64> {
        None
    }
    /// Whether this pedido no longer waits on the dev: already delivered
    /// or final, proven stopped, or a lens whose verdict is written.
    fn pedido_cerrado(&self) -> bool {
        false
    }
    /// The dev's last text, for the one `[bloqueo]` naming what it said
    /// last. Empty when the observation cannot tell.
    fn ultimo_texto(&self) -> String {
        String::new()
    }
    /// The watched pedido id, named in that `[bloqueo]`.
    fn pedido(&self) -> String {
        String::new()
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
    /// This pid was already ended and proven dead: never signal it again —
    /// the number may belong to an unrelated process by now.
    cerrado: bool,
}

impl Vigilado {
    /// Watches `pid`: the launcher's child the vigia follows until it ends.
    #[must_use]
    pub fn nuevo(pid: u64) -> Self {
        Self {
            pid,
            cerrado: false,
        }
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
        if self.cerrado {
            return;
        }
        if !self.viva() {
            self.cerrado = true;
            return;
        }
        if let Ok(pid) = i32::try_from(self.pid) {
            // candado-detencion: acepta-sin-prueba: el dueño del proceso ya
            // pidió la detención; un árbol que sobrevive al SIGKILL no tiene
            // otra salida desde aquí.
            let _ = relay_core::proceso::terminar_arbol(pid);
        }
        if !self.viva() {
            self.cerrado = true;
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
    /// This stretch already woke the closed turn once: a second equal
    /// silence escalates to `[bloqueo]` instead of waking again.
    despertado_silencio: bool,
    /// Store activity last seen: before any wake, a newer write is the
    /// dev moving again, so the stretch (and its one wake / one
    /// `[bloqueo]`) starts over. After a wake it is only tracked: the
    /// wake message itself writes activity, and only a tool part newer
    /// than the wake restarts the stretch.
    actividad_vista: Option<i64>,
    /// Newest tool use when the wake succeeded: a later tool part is the
    /// dev moving again after that wake, so a new silence may wake once
    /// more (and only then).
    herramienta_al_despertar: Option<i64>,
    /// The watched CLI was ended to wake the session: the watcher stays
    /// on the store after it, instead of reading the end as a death.
    cli_cerrado_por_despertar: bool,
    /// The one `[bloqueo]` of this stretch already went out.
    bloqueado_silencio: bool,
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
            despertado_silencio: false,
            actividad_vista: None,
            herramienta_al_despertar: None,
            cli_cerrado_por_despertar: false,
            bloqueado_silencio: false,
        }
    }

    /// A new stretch begins (new output, a tool or a process of the dev
    /// running again): the silence clock and its one wake / one
    /// `[bloqueo]` may come once more.
    fn reiniciar_tramo(&mut self) {
        self.callado = 0;
        self.avisado_silencio = false;
        self.despertado_silencio = false;
        self.herramienta_al_despertar = None;
        self.bloqueado_silencio = false;
    }

    /// The one `[bloqueo]` of this stretch: the pedido and the dev's
    /// last text, to the supervisor. `motivo` separates a refused wake
    /// from a second silence after a wake that went unanswered.
    fn avisar_bloqueo_silencio(&mut self, o: &mut impl Ojos, sin_s: u64, motivo: &str) {
        self.bloqueado_silencio = true;
        let plano: String = o
            .ultimo_texto()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let texto = if plano.is_empty() {
            "(sin último texto)".to_string()
        } else {
            plano.chars().take(400).collect()
        };
        let pedido = o.pedido();
        let pedido = if pedido.is_empty() {
            self.ticket.as_str()
        } else {
            pedido.as_str()
        };
        let aviso = format!(
            "[bloqueo] {} ({}): pedido {pedido} quedó en silencio con el turno cerrado \
             ({motivo}). Último texto del dev: {texto}",
            self.sid, self.pm
        );
        o.avisar("decision", &aviso);
        if self.asistente_aparte {
            o.avisar("al-dueno", &aviso);
        }
        o.registrar(sin_s, "bloqueo-silencio", motivo);
    }

    /// One more quiet period. The watched process rides `p`: liveness is
    /// the shared handle, everything else `o`. Silence never interrupts a
    /// turn that is still open; the one interruption is ending the
    /// watched CLI before waking a closed turn, proven ended first.
    pub fn silencio(&mut self, o: &mut impl Ojos, p: &mut impl Proceso) {
        self.callado += 1;
        let Some(herramienta) = o.herramienta() else {
            return;
        };
        if let Some(actividad) = o.actividad() {
            // Before any wake, a newer store write is the session moving:
            // a new stretch starts, so a later silence may wake it once
            // more. After a wake the write is tracked but does not restart
            // the stretch: the wake message itself lands in the store
            // (`session_message`), so counting it would clear
            // `despertado_silencio` and wake forever, never blocking.
            let nueva = self.actividad_vista.is_some_and(|vista| actividad > vista);
            self.actividad_vista = Some(
                self.actividad_vista
                    .map_or(actividad, |vista| vista.max(actividad)),
            );
            if nueva && !self.despertado_silencio {
                self.reiniciar_tramo();
            }
        }
        if self.despertado_silencio {
            // After the wake, only the dev using a tool restarts the
            // stretch: a `tool` part newer than the wake. A user or
            // synthetic message and loose model text raise the activity
            // above without using a tool, so they are not progress.
            let uso = match (o.ultima_herramienta(), self.herramienta_al_despertar) {
                (Some(actual), Some(base)) => actual > base,
                (Some(_), None) => true,
                _ => false,
            };
            if uso {
                self.reiniciar_tramo();
            }
        }
        if let Some((tool, inicio)) = herramienta {
            // A running tool is activity, not model silence: the silence
            // clock starts again when it ends.
            self.reiniciar_tramo();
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
            self.reiniciar_tramo();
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
        if (sin_s as f64) < self.silencio_min * 60.0 {
            return;
        }
        if !o.turno_cerrado() || o.pedido_cerrado() {
            if self.avisado_silencio {
                return;
            }
            self.avisado_silencio = true;
            // AVISOS-SOLO-ACCION: dev silence is a fact in the watcher log,
            // never a mailbox row. Only the busy-tool escalation above
            // notifies. An open turn (the model is generating) and a
            // pedido that no longer waits are never woken here.
            o.registrar(sin_s, "silencio", "aviso de silencio, sin corte");
            return;
        }
        if self.bloqueado_silencio {
            return;
        }
        if !self.despertado_silencio {
            // Turn closed, no tool, no live work of its own (held above)
            // and the pedido still waits: the dev is most likely parked
            // on a lost harness notice. The watched CLI still attends the
            // session from its own standalone server, so end that one
            // process (and its private server) through the shared process
            // owner and prove it ended before waking the same session
            // through the `reanudar` door `tras_fin` uses: only then is a
            // single process attending it. A CLI that does not end is
            // never woken around — two servers could open a turn each.
            // The pedido may stop waiting on this watcher between the
            // check above and the wake (delivered and relaunched with
            // another session): re-read it right before ending the CLI
            // and right before resuming, and stay silent in that case.
            // The CLI is only asked to end while it lives and never
            // after it was already ended: a dead pid may be reused.
            if o.pedido_cerrado() {
                return;
            }
            if !self.cli_cerrado_por_despertar && p.viva() {
                p.matar();
                if p.viva() {
                    self.avisar_bloqueo_silencio(
                        o,
                        sin_s,
                        "el CLI vigilado no terminó al pedirle el cierre: no se reanudó \
                         la sesión para no atenderla dos veces",
                    );
                    return;
                }
            }
            if o.pedido_cerrado() {
                return;
            }
            self.cli_cerrado_por_despertar = true;
            let texto = "[reanudar] Tu turno quedó cerrado esperando un aviso y tu \
                 trabajo en segundo plano ya terminó. Lee la salida de ese trabajo \
                 y sigue: entrega con dev_worktree entregar o escribe [bloqueo] \
                 al supervisor si falta algo.";
            if o.reanudar(texto) {
                self.despertado_silencio = true;
                self.herramienta_al_despertar = o.ultima_herramienta();
                self.avisado_silencio = true;
                // The escalation below waits for another equal silence.
                self.callado = 0;
                o.registrar(
                    sin_s,
                    "despertado",
                    "turno cerrado en silencio; sesión reanudada",
                );
                return;
            }
            self.avisar_bloqueo_silencio(o, sin_s, "el harness no pudo reanudar la sesión");
            return;
        }
        self.avisar_bloqueo_silencio(
            o,
            sin_s,
            "ya se despertó la sesión una vez y el silencio se repitió",
        );
    }

    /// Watches until the CLI ends, checking every `paso`. The fake clock of
    /// a double advances with the eyes: the live handle ignores `fijar_ahora`
    /// and the fake sleep ends exactly when the test says. When a wake ends
    /// the CLI on purpose, the watch does not read that end as the dev's
    /// death: it stays on the session's store (the resumed turn runs in
    /// the shared service, beyond the output file; only a tool part after
    /// the wake restarts the stretch there) until the pedido no longer
    /// waits or the one `[bloqueo]` goes out.
    pub fn vigilar(&mut self, o: &mut impl Ojos, p: &mut impl Proceso, paso: Duration) {
        let vigilado = p.pid();
        let mut tamano = o.tamano();
        let mut desde = o.ahora_ms();
        while p.viva() || (self.cli_cerrado_por_despertar && !self.bloqueado_silencio) {
            o.dormir(paso);
            p.fijar_ahora(o.ahora_ms() as f64 / 1000.0);
            if !p.viva() {
                // Post-wake: no output file grows; a second silence and
                // a tool after the wake are what `silencio` reads in the
                // store.
                if o.ahora_ms() - desde >= (self.plazo_s * 1000) as i64 {
                    if o.pedido_cerrado() {
                        break;
                    }
                    self.silencio(o, p);
                    desde = o.ahora_ms();
                }
                continue;
            }
            let ahora = o.tamano();
            if ahora != tamano {
                tamano = ahora;
                desde = o.ahora_ms();
                // New output, new stretch: the notice may come once more,
                // and a dev that retoma y escribe may be woken again after
                // a later silence.
                self.reiniciar_tramo();
            } else if o.ahora_ms() - desde >= (self.plazo_s * 1000) as i64 {
                self.silencio(o, p);
                desde = o.ahora_ms();
                if self.bloqueado_silencio {
                    break;
                }
            }
        }
        if !self.cli_cerrado_por_despertar && !self.bloqueado_silencio {
            self.tras_fin(o, vigilado);
        }
    }

    /// After the CLI ended (DEV-NO-CIERRA-ESPERANDO): a turn that left its
    /// own commands running in the background is not finished. The launcher
    /// cannot carry their output (the harness owns it), so it resumes the
    /// same session once, naming every command: the session lives again to
    /// receive the results and deliver. A command already resumed, by this
    /// watcher or an earlier one, never repeats.
    ///
    /// Without background work (DEV-CAIDO-SE-REANUDA): a process that ended
    /// while the pedido still waits on the dev is a cut turn, not a finish
    /// — the CLI is already dead, so resuming the same session through the
    /// shared service never puts two processes on it. It resumes once per
    /// session, under the same `.reanudados` mark, telling the dev its
    /// work stays in the worktree. The mark is written whether the harness
    /// took the resume or refused it: a refused or second cut never
    /// resumes again, and the sweep reads the mark to land `Caido` at once
    /// instead of waiting out recent worktree activity. Accepted and
    /// refused read differently there, though: an accepted resume also
    /// stamps its instant and only counts as a second cut once the short
    /// margin since it has passed, while a refused one is spent at once.
    /// A pedido that no longer waits (delivered, closed, stopped on
    /// purpose) never resumes, and neither does a dev whose last text
    /// carries `[bloqueo]`: it stopped on purpose, it was not cut.
    pub fn tras_fin(&mut self, o: &mut impl Ojos, vigilado: u32) {
        let fondo = o.fondo(vigilado);
        let pendientes: Vec<Fondo> = fondo
            .iter()
            .filter(|fondo| !o.ya_reanudado(&fondo.clave))
            .cloned()
            .collect();
        if pendientes.is_empty() {
            // Background work that was already resumed never resumes a
            // second time, not even as a cut turn.
            if !fondo.is_empty() {
                return;
            }
            if o.pedido_cerrado() {
                return;
            }
            // A dev that closed its turn with `[bloqueo]` stopped on
            // purpose, it was not cut: no resume and no mark, the
            // pre-existing path stands.
            if o.ultimo_texto().contains("[bloqueo]") {
                return;
            }
            let clave = if self.sid.is_empty() {
                format!("corte-pid:{vigilado}")
            } else {
                relay_engine_base::lanzador::tick::clave_corte(&self.sid)
            };
            if o.ya_reanudado(&clave) {
                return;
            }
            let texto = "[reanudar] Tu turno se cortó: el proceso terminó \
                 sin entregar y sin trabajo en segundo plano vivo. Tu \
                 trabajo sigue en el worktree; retómalo y continúa hasta \
                 entregar con dev_worktree entregar, o escribe [bloqueo] \
                 al supervisor si falta algo.";
            if o.reanudar(texto) {
                o.marcar_reanudado(&clave);
                // Accepted is not refused: the companion mark stamps the
                // resume instant, and the sweep only counts this as a
                // second cut once the short margin since it has passed
                // (the queued message is not busy yet).
                o.marcar_reanudado(&relay_engine_base::lanzador::tick::clave_corte_aceptada(
                    &self.sid,
                    o.ahora_ms() as f64 / 1000.0,
                ));
                o.registrar(0, "reanudado", "turno cortado sin trabajo en segundo plano");
            } else {
                o.marcar_reanudado(&clave);
                o.registrar(
                    0,
                    "reanudado-rechazado",
                    "turno cortado sin trabajo en segundo plano; \
                     el harness no pudo reanudar la sesión",
                );
            }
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
             tengas, entrega con dev_worktree entregar o escribe [bloqueo] al supervisor.",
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
