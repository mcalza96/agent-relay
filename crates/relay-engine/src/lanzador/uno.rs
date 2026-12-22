//! One tick of the launcher (RUST-91A-LANZADOR L3): ports
//! `launch.try_launch_one`. Under the launch lock it reconciles orphan
//! claims, asks the machine quota, walks the FIFO queue (pause owner,
//! exhausted harness, refusals) and claims the first launchable request;
//! the launch itself runs outside the lock.

use crate::lanzador::elegir::Candidato;
use crate::lanzador::vivos::tipo_de;
use relay_engine_base::cupo::Tipo;
use relay_engine_base::lanzador::tick::{MotivoFallo, Omitido};
use std::collections::BTreeSet;

/// What the tick did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resultado {
    Vacio,
    Lanzado(String),
    /// The launch of this request failed; it carries its id so a pass can
    /// move on to the next request without retrying it in the same pass.
    Fallo(String),
}

/// What one whole pass over the queue did.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Pass {
    /// Session of the last request launched in the pass.
    pub last_launched: Option<String>,
    /// Id of the first request whose launch failed in the pass.
    pub first_failure: Option<String>,
}

impl Pass {
    /// The pass as one tick result: a failure outranks a launch, so the
    /// notice and the record of a failed pass do not change.
    #[must_use]
    pub fn resultado(&self) -> Resultado {
        match &self.first_failure {
            Some(id) => Resultado::Fallo(id.clone()),
            None => self
                .last_launched
                .clone()
                .map_or(Resultado::Vacio, Resultado::Lanzado),
        }
    }

    /// Whether the pass launched anything.
    #[must_use]
    pub fn launched(&self) -> bool {
        self.last_launched.is_some()
    }
}

/// The world of one tick, one method per effect.
pub trait Tick {
    /// Takes the launch-queue lock (`inbox.launch_lock`).
    fn acquire(&mut self) {}
    /// Takes the machine-wide lock: the count, the quota decision and the
    /// claim of one slot happen under it, so two gestiones ticking at once
    /// cannot pass the same free slot. Released with
    /// [`Tick::soltar_maquina`] right after the claim.
    fn candado_maquina(&mut self) {}
    /// Releases it: receipt projections take it themselves.
    fn soltar(&mut self) {}
    /// Releases the machine-wide lock, right after the claim.
    fn soltar_maquina(&mut self) {}
    fn reconciliar(&mut self);
    /// The harness service is down and its wait still runs: no launch until
    /// the deadline (LANZAMIENTO-SIN-DEV). The deadline's own fire wakes the
    /// launcher again, so the wait costs no polling.
    fn espera_servicio(&mut self) -> Option<String> {
        None
    }
    /// `(live here of the lane, of them unknown)`.
    fn vivos(&mut self, tipo: Tipo) -> (usize, usize);
    /// Whether one more of the lane fits, with this inbox's live count.
    fn puede(&mut self, tipo: Tipo, vivos_local: usize) -> (bool, Option<String>);
    /// Logs the full quota of the lane (once per count).
    fn cupo_lleno(&mut self, tipo: Tipo, vivos: usize, desconocidos: usize, razon: Option<&str>);
    fn cupo_libre(&mut self, tipo: Tipo);
    /// Notes a quiet queue once per episode: pending requests in a lane
    /// with room that none launched, each with its skip reason
    /// (`COLA-QUIETA-CON-MOTIVO`). The consumer deduplicates the signature.
    fn cola_quieta(&mut self, _omitidos: &[Omitido]) {}
    /// A launch closed the quiet episode: the next one is noted again.
    fn cola_activa(&mut self) {}
    fn cola(&mut self) -> Vec<Candidato>;
    /// `Some(owner)` while a pause is in force (`None` owner: nobody launches).
    fn pausa(&mut self) -> Option<Option<String>>;
    /// The harness in force for the candidate (its own or the project's).
    fn harness(&self, c: &Candidato) -> String;
    fn cuota_agotada(&self, harness: &str) -> bool;
    fn omitir(&mut self, motivo: &str);
    /// Whether `c` waits on a predecessor: resolved here (a closed one
    /// releases the wait) and skipped silently while it waits. Runs before
    /// [`Tick::rechazo`], so a wait never blocks; a discarded predecessor is
    /// the one notice the real tick sends from it.
    fn waiting(&mut self, _c: &mut Candidato) -> bool {
        false
    }
    /// Why `c` cannot launch (harness port, guard, live delivery, prompt,
    /// project); fills what the launch needs on success.
    fn rechazo(&mut self, c: &mut Candidato, harness: &str) -> Option<String>;
    /// Blocks with `error` and notifies; `false` when it already was.
    fn bloquear(&mut self, c: &mut Candidato, error: &str) -> bool;
    fn reclamar(&mut self, c: &mut Candidato) -> Result<(), String>;
    fn proyectar(&mut self, id: &str, cambio: &str);
    fn reap(&mut self);
    fn lanzar(&mut self, c: Candidato) -> Option<String>;
}

/// The pedido's own id for the log, its ticket when it has none.
fn id_de(c: &Candidato) -> String {
    c.campo("id")
        .or_else(|| c.campo("ticket"))
        .unwrap_or("")
        .to_string()
}

/// One whole pass over the queue, the loop both the motor tick and
/// `relay lanzar` run: `renew` runs before every tick (the manual
/// launcher's lease renewal; the motor passes a no-op). A launch is
/// remembered and the pass goes on; a failure is remembered (the first
/// one wins) and the pass moves on to the next request, excluding the
/// failed one for the rest of this pass so it is attempted at most once
/// here — its later retry follows the usual path. The pass ends when a
/// tick finds nothing more to launch.
pub fn drain(t: &mut impl Tick, vista: &mut BTreeSet<String>, renew: &mut dyn FnMut()) -> Pass {
    let mut pass = Pass::default();
    let mut failed: BTreeSet<String> = BTreeSet::new();
    loop {
        renew();
        match uno_excluding(t, vista, &failed) {
            Resultado::Vacio => return pass,
            Resultado::Lanzado(sid) => pass.last_launched = Some(sid),
            Resultado::Fallo(id) => {
                failed.insert(id.clone());
                pass.first_failure.get_or_insert(id);
            }
        }
    }
}

/// `try_launch_one`; `vista` keeps the harnesses already logged as
/// exhausted in this loop (one line per tick and harness).
pub fn uno(t: &mut impl Tick, vista: &mut BTreeSet<String>) -> Resultado {
    uno_excluding(t, vista, &BTreeSet::new())
}

/// What the pre-quota walk decided for one queued order: its pause and
/// exhausted-harness skips (with their note texts) and its wait, resolved
/// once per tick before the quota is asked. `harness` is the name the
/// refusal check needs, resolved here with the quota skip it feeds.
struct Previo {
    excluido: bool,
    pausa: Option<String>,
    cuota: Option<String>,
    harness: String,
    esperando: bool,
}

impl Previo {
    /// Whether the order can still launch this tick, so its lane needs a
    /// quota answer.
    fn lanzable(&self) -> bool {
        !self.excluido && self.pausa.is_none() && self.cuota.is_none() && !self.esperando
    }
}

/// The pre-quota verdict of one order, in the walk's own order: excluded
/// (already attempted in this pass), pause, exhausted harness, wait.
fn previo(
    t: &mut impl Tick,
    vista: &mut BTreeSet<String>,
    pausa: &Option<Option<String>>,
    c: &mut Candidato,
    exclude: &BTreeSet<String>,
) -> Previo {
    let mut previo = Previo {
        excluido: exclude.contains(&id_de(c)),
        pausa: None,
        cuota: None,
        harness: String::new(),
        esperando: false,
    };
    if previo.excluido {
        return previo;
    }
    if let Some(dueno) = pausa {
        if c.campo("pm") != dueno.as_deref() {
            previo.pausa = Some(match dueno {
                Some(dueno) => format!("pausa de {dueno}"),
                None => "pausa: nadie lanza".to_string(),
            });
            return previo;
        }
    }
    let nombre = t.harness(c);
    if t.cuota_agotada(&nombre) {
        if vista.insert(nombre.clone()) {
            t.omitir(&format!("cuota {nombre} agotada; se omite el harness"));
        }
        previo.cuota = Some(format!("cuota {nombre} agotada"));
        return previo;
    }
    previo.harness = nombre;
    previo.esperando = t.waiting(c);
    previo
}

/// `uno` skipping the requests in `exclude` (already attempted in this
/// pass): a skipped one leaves no notice behind.
fn uno_excluding(
    t: &mut impl Tick,
    vista: &mut BTreeSet<String>,
    exclude: &BTreeSet<String>,
) -> Resultado {
    t.acquire();
    t.candado_maquina();
    t.reconciliar();
    if let Some(motivo) = t.espera_servicio() {
        // The service/fetch wait exits before the quota is asked, and
        // asking would clear the retry deadline the wait runs on: every
        // pending request is noted with this reason instead.
        let omitidos: Vec<Omitido> = t
            .cola()
            .iter()
            .map(|c| Omitido::con_fallo(id_de(c), MotivoFallo::EsperaDeServicioORed, &motivo))
            .collect();
        if !omitidos.is_empty() {
            t.cola_quieta(&omitidos);
        }
        t.soltar_maquina();
        t.soltar();
        return Resultado::Vacio;
    }
    let pausa = t.pausa();
    let mut cola = t.cola();
    // Each order's wait is resolved once, before any quota probe: an order
    // waiting on an open predecessor (or paused out, or on an exhausted
    // harness) cannot launch this tick whatever the quota says, so a lane
    // whose orders all wait needs no probe at all. Until now the quota
    // probes ran first — `puede` re-checks every queued order of the
    // asking project (and counts the other projects') — and the wait was
    // paid again inside the walk. The walk below consumes these verdicts
    // instead of re-asking; the discard notice inside `waiting` may now
    // fire on a pass whose lane turns out full, but what launches, and
    // when, does not change.
    let mut previos: Vec<Previo> = Vec::with_capacity(cola.len());
    for c in &mut cola {
        previos.push(previo(t, vista, &pausa, c, exclude));
    }
    // Each lane that still has a launchable order asks its own quota, once
    // per tick: a full dev quota never holds a lens, nor a full review
    // round the next dev.
    let mut respuestas: Vec<(Tipo, bool, usize, usize, Option<String>)> = Vec::new();
    for tipo in Tipo::TODOS {
        if !cola
            .iter()
            .zip(&previos)
            .any(|(c, p)| p.lanzable() && tipo_de(&c.datos) == tipo)
        {
            continue;
        }
        let (vivos, desconocidos) = t.vivos(tipo);
        let (puede, razon) = t.puede(tipo, vivos);
        respuestas.push((tipo, puede, vivos, desconocidos, razon));
    }
    // Room first: a free lane clears the retry mark a full lane would leave.
    for (tipo, puede, ..) in &respuestas {
        if *puede {
            t.cupo_libre(*tipo);
        }
    }
    for (tipo, puede, vivos, desconocidos, razon) in &respuestas {
        if !*puede {
            t.cupo_lleno(*tipo, *vivos, *desconocidos, razon.as_deref());
        }
    }
    let libre = |tipo: Tipo| {
        respuestas
            .iter()
            .any(|(vista, puede, ..)| *vista == tipo && *puede)
    };
    let mut cambios: Vec<(String, &str)> = Vec::new();
    // Pending requests in a lane with room that this tick did not launch,
    // with the reason each was skipped (COLA-QUIETA-CON-MOTIVO).
    let mut omitidos: Vec<Omitido> = Vec::new();
    let mut errores_reclamar: Vec<Omitido> = Vec::new();
    let mut elegido = None;
    for (mut c, previo) in cola.into_iter().zip(previos) {
        if previo.excluido {
            continue;
        }
        let id = c.campo("id").unwrap_or("").to_string();
        if let Some(motivo) = &previo.pausa {
            omitidos.push(Omitido::new(id_de(&c), motivo.clone()));
            continue;
        }
        if let Some(motivo) = &previo.cuota {
            omitidos.push(Omitido::new(id_de(&c), motivo.clone()));
            continue;
        }
        if previo.esperando {
            omitidos.push(Omitido::new(id_de(&c), "predecesor abierto"));
            continue;
        }
        if !libre(tipo_de(&c.datos)) {
            continue;
        }
        if let Some(error) = t.rechazo(&mut c, &previo.harness) {
            if t.bloquear(&mut c, &error) {
                cambios.push((id.clone(), "bloqueado"));
            }
            continue;
        }
        if c.campo("status") == Some("blocked") {
            cambios.push((id.clone(), "encolado"));
        }
        match t.reclamar(&mut c) {
            Ok(()) => {
                elegido = Some(c);
                break;
            }
            // The error carries the pedido's id and the walk goes on with
            // the next one; this pedido stays queued for the next pass.
            Err(error) => {
                let omitido = Omitido::con_fallo(id_de(&c), MotivoFallo::ErrorAlReservar, &error);
                errores_reclamar.push(omitido.clone());
                omitidos.push(omitido);
            }
        }
    }
    // The slot is taken (the claim row is what the other gestion counts):
    // the machine lock is released before the slow launch.
    t.soltar_maquina();
    t.soltar();
    for (id, cambio) in &cambios {
        t.proyectar(id, cambio);
    }
    let Some(c) = elegido else {
        if !omitidos.is_empty() {
            t.cola_quieta(&omitidos);
        }
        return Resultado::Vacio;
    };
    // Something launched: the quiet episode closes, and a claim error on
    // an earlier pedido is still on record before the launch runs.
    t.cola_activa();
    if !errores_reclamar.is_empty() {
        t.cola_quieta(&errores_reclamar);
    }
    t.reap();
    let failed_id = id_de(&c);
    match t.lanzar(c) {
        Some(sid) => Resultado::Lanzado(sid),
        None => Resultado::Fallo(failed_id),
    }
}
