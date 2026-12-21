//! One tick of the launcher (RUST-91A-LANZADOR L3): ports
//! `launch.try_launch_one`. Under the launch lock it reconciles orphan
//! claims, asks the machine quota, walks the FIFO queue (pause owner,
//! exhausted harness, refusals) and claims the first launchable request;
//! the launch itself runs outside the lock.

use super::elegir::Candidato;
use std::collections::BTreeSet;

/// What the tick did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resultado {
    Vacio,
    Lanzado(String),
    Fallo,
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
    /// `(live here, of them unknown)`.
    fn vivos(&mut self) -> (usize, usize);
    fn puede(&mut self, vivos_local: usize) -> (bool, Option<String>);
    /// Whether `c` may take a slot now: each lane asks its own share (the dev
    /// fair share, the reviewer cap). The machine cap was asked by
    /// [`Tick::puede`] already. A double that declares none keeps the old
    /// answer.
    fn cupo(&mut self, _c: &Candidato, vivos_local: usize) -> (bool, Option<String>) {
        self.puede(vivos_local)
    }
    /// Logs the full quota (once per count).
    fn cupo_lleno(&mut self, vivos: usize, desconocidos: usize, razon: Option<&str>);
    fn cupo_libre(&mut self);
    fn cola(&mut self) -> Vec<Candidato>;
    /// `Some(owner)` while a pause is in force (`None` owner: nobody launches).
    fn pausa(&mut self) -> Option<Option<String>>;
    /// The harness in force for the candidate (its own or the project's).
    fn harness(&self, c: &Candidato) -> String;
    fn cuota_agotada(&self, harness: &str) -> bool;
    fn omitir(&mut self, motivo: &str);
    /// Whether `c` waits on a predecessor: resolved here (a closed one
    /// releases the wait) and skipped silently while it waits. Runs before
    /// [`Tick::rechazo`], so a wait never blocks nor notifies.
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

/// `try_launch_one`; `vista` keeps the harnesses already logged as
/// exhausted in this loop (one line per tick and harness).
pub fn uno(t: &mut impl Tick, vista: &mut BTreeSet<String>) -> Resultado {
    t.acquire();
    t.candado_maquina();
    t.reconciliar();
    if t.espera_servicio().is_some() {
        t.soltar_maquina();
        t.soltar();
        return Resultado::Vacio;
    }
    let (vivos, desconocidos) = t.vivos();
    let (puede, razon) = t.puede(vivos);
    if !puede {
        t.cupo_lleno(vivos, desconocidos, razon.as_deref());
        t.soltar_maquina();
        t.soltar();
        return Resultado::Vacio;
    }
    t.cupo_libre();
    let pausa = t.pausa();
    let mut cambios: Vec<(String, &str)> = Vec::new();
    let mut elegido = None;
    let mut sin_cupo_dicho = false;
    for mut c in t.cola() {
        if let Some(dueno) = &pausa {
            if c.campo("pm") != dueno.as_deref() {
                continue;
            }
        }
        let nombre = t.harness(&c);
        if t.cuota_agotada(&nombre) {
            if vista.insert(nombre.clone()) {
                t.omitir(&format!("cuota {nombre} agotada; se omite el harness"));
            }
            continue;
        }
        // Each lane (dev fair share, reviewer cap) is asked per candidate:
        // a full dev share no longer blocks the review round.
        let (cupo, razon) = t.cupo(&c, vivos);
        if !cupo {
            if !sin_cupo_dicho {
                t.cupo_lleno(vivos, desconocidos, razon.as_deref());
                sin_cupo_dicho = true;
            }
            continue;
        }
        let id = c.campo("id").unwrap_or("").to_string();
        if t.waiting(&mut c) {
            continue;
        }
        if let Some(error) = t.rechazo(&mut c, &nombre) {
            if t.bloquear(&mut c, &error) {
                cambios.push((id, "bloqueado"));
            }
            continue;
        }
        if c.campo("status") == Some("blocked") {
            cambios.push((id, "encolado"));
        }
        if t.reclamar(&mut c).is_ok() {
            elegido = Some(c);
        }
        break;
    }
    // The slot is taken (the claim row is what the other gestion counts):
    // the machine lock is released before the slow launch.
    t.soltar_maquina();
    t.soltar();
    for (id, cambio) in &cambios {
        t.proyectar(id, cambio);
    }
    let Some(c) = elegido else {
        return Resultado::Vacio;
    };
    t.reap();
    match t.lanzar(c) {
        Some(sid) => Resultado::Lanzado(sid),
        None => Resultado::Fallo,
    }
}
