//! Process supervisor: every dev is an owned child, the quota counts handles (RUST-51).
//!
//! Ports `launch`, `reservas`, `procesos`, `pid` and `worktree_marker`.
//! The engine spawns each session as a child in its own process group with
//! kill-on-drop; discarding or stopping kills the whole group. The machine
//! quota with a fair share per project ([`crate::cupo`]) counts the live
//! handles the supervisor owns. Pid files on disk only serve to adopt
//! sessions on restart ([`crate::adoptar`]); the capacity is handed to the
//! session by argument or file, never by an inherited variable.
//!
//! The live engine wires `tokio::process` to [`relay_core::entorno::Criador`]
//! (RUST-54/55); the quota, the adoption and every rule below already run on
//! the traits, with a single common double in [`relay_core::testkit`]: no
//! real `sleep`, no real pids in unit tests.
#![forbid(unsafe_code)]

use std::collections::HashMap;

use relay_core::entorno::Proceso;
use serde_json::Value;
use thiserror::Error;

use crate::cupo::{Cupo, Rechazo};

/// What can go wrong while stopping a child.
#[derive(Debug, Error)]
pub enum ErrorGrupo {
    /// The process group cannot be signaled.
    #[error("no se mata el grupo {grupo}: {detalle}")]
    Senal { grupo: u32, detalle: String },
}

/// Kills the whole process group, so no orphan keeps a quota or a lock
/// (family I: PID-ZOMBIE, LIDER-HIJO, TEST-PREVIEW-HUERFANO).
#[cfg(unix)]
pub fn matar_grupo(grupo: u32) -> Result<(), ErrorGrupo> {
    use nix::sys::signal::{killpg, Signal};
    use nix::unistd::Pid;
    killpg(Pid::from_raw(grupo as i32), Signal::SIGKILL).map_err(|e| ErrorGrupo::Senal {
        grupo,
        detalle: e.to_string(),
    })
}

/// No process groups off unix; the child handle alone owns the session.
#[cfg(not(unix))]
pub fn matar_grupo(grupo: u32) -> Result<(), ErrorGrupo> {
    Err(ErrorGrupo::Senal {
        grupo,
        detalle: "sin grupos de procesos fuera de unix".to_string(),
    })
}

/// Owned children by session: the quota counts these handles, never pids.
pub struct Supervisor<P: Proceso> {
    cupo: Cupo,
    hijos: HashMap<String, P>,
    /// Children spawned through this supervisor (adoptions do not count).
    lanzamientos: u64,
}

impl<P: Proceso> Supervisor<P> {
    /// Supervisor with room for `tope` live handles machine-wide.
    pub fn nuevo(tope: usize) -> Self {
        Self {
            cupo: Cupo::nuevo(tope),
            hijos: HashMap::new(),
            lanzamientos: 0,
        }
    }

    /// Live handles right now.
    pub fn vivos(&self) -> usize {
        self.hijos.len()
    }

    /// Children spawned through this supervisor (never adoptions).
    pub fn lanzamientos(&self) -> u64 {
        self.lanzamientos
    }

    /// Sessions owned right now, sorted.
    pub fn sesiones(&self) -> Vec<String> {
        let mut sesiones: Vec<String> = self.hijos.keys().cloned().collect();
        sesiones.sort();
        sesiones
    }

    /// Records a spawned child under `sesion`, taking one quota slot.
    /// Call it right after spawning through the [`relay_core::entorno::Criador`].
    pub fn registrar(&mut self, sesion: &str, hijo: P, proyecto: &str) -> Result<(), Rechazo> {
        self.cupo.reservar(sesion, proyecto)?;
        self.hijos.insert(sesion.to_string(), hijo);
        self.lanzamientos += 1;
        Ok(())
    }

    /// Adopts a live session after a restart: counts quota, never launches.
    /// Unknown or duplicate sessions are rejected; use [`crate::adoptar::filtrar`]
    /// first so only live, unowned sessions arrive here.
    pub fn adoptar(&mut self, sesion: &str, hijo: P, proyecto: &str) -> Result<(), Rechazo> {
        if self.hijos.contains_key(sesion) {
            return Err(Rechazo::Lleno {
                vivos: self.hijos.len(),
                tope: self.cupo.tope(),
            });
        }
        self.cupo.reservar(sesion, proyecto)?;
        self.hijos.insert(sesion.to_string(), hijo);
        Ok(())
    }

    /// Stops a session: kills the whole group and frees its quota slot.
    /// False when the session was not owned.
    pub fn detener(&mut self, sesion: &str) -> bool {
        if let Some(mut hijo) = self.hijos.remove(sesion) {
            hijo.matar();
            let _ = matar_grupo(hijo.pid());
            self.cupo.liberar(sesion);
            true
        } else {
            false
        }
    }

    /// Advances the liveness clock of every child (the engine tick calls it
    /// before reaping, so a fake `sleep` ends exactly when the test says).
    pub fn avanzar(&mut self, ahora: f64) {
        for hijo in self.hijos.values_mut() {
            hijo.fijar_ahora(ahora);
        }
    }

    /// Reaps finished children and frees their quota slots.
    ///
    /// A finished child frees its slot on the next reap, well under a second
    /// of engine time (criterion 2 runs this over the fake clock). Returns
    /// the freed sessions, sorted.
    pub fn cosechar(&mut self) -> Vec<String> {
        let mut libres: Vec<String> = self
            .hijos
            .iter()
            .filter(|(_, hijo)| !hijo.viva())
            .map(|(sesion, _)| sesion.clone())
            .collect();
        libres.sort();
        for sesion in &libres {
            self.hijos.remove(sesion);
            self.cupo.liberar(sesion);
        }
        libres
    }
}

/// Serves the `motor` bridge ops owned by this ticket; `Err` names the
/// unknown op for the caller log. The JSON plumbing lives in [`crate::ops`];
/// the decisions live here, in [`crate::cupo`] and in [`crate::adoptar`].
pub fn ops(op: &str, payload: &Value) -> Result<Value, String> {
    match op {
        "pid.clasificar" => Ok(crate::ops::clasificar_op(payload)),
        "procesos.parsear_tabla" => Ok(crate::ops::parsear_tabla_op(payload)),
        "procesos.script_en" => Ok(crate::ops::script_en_op(payload)),
        "procesos.por_ejecutable" => Ok(crate::ops::por_ejecutable_op(payload)),
        "procesos.base" => Ok(crate::ops::base_op(payload)),
        "procesos.contar_relay" => Ok(crate::ops::contar_relay_op(payload)),
        "reserva.titulo" => Ok(crate::ops::titulo_op(payload)),
        "reserva.vencida" => Ok(crate::ops::vencida_op(payload)),
        "reserva.accion" => Ok(crate::ops::accion_op(payload)),
        "reserva.motivo_incierto" => Ok(crate::ops::motivo_incierto_op(payload)),
        "worktree.gitdir_de" => Ok(crate::ops::gitdir_de_op(payload)),
        "worktree.validar" => Ok(crate::ops::validar_op(payload)),
        "worktree.barrido" => Ok(crate::ops::barrido_op(payload)),
        "worktree.clasificar" => Ok(crate::ops_worktree::worktree_clasificar_op(payload)),
        "worktree.retiro" => Ok(crate::ops_worktree::worktree_retiro_op(payload)),
        "worktree.buzones" => Ok(crate::ops_worktree::buzones_op(payload)),
        "worktree.topes" => Ok(crate::ops_worktree::topes_op(payload)),
        "worktree.config_valida" => Ok(crate::ops_worktree::config_valida_op(payload)),
        "cupo.puede_lanzar" => crate::cupo::op_puede_lanzar(payload),
        "adoptar.filtrar" => crate::adoptar::op_filtrar(payload),
        "reaccion.resume" => crate::reacciones::op_resume(payload),
        _ => Err(format!("motor: op desconocida ({op})")),
    }
}
