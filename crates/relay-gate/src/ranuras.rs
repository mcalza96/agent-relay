//! RESOURCES-SLOTS: heavy commands take a slot from one machine-wide limit.
//!
//! The project declares which commands are heavy (`[resources.heavy]`); the
//! core puts a shim for each declared program first on PATH, and the shim
//! runs `relay recursos slot`, which takes one of N file locks before it
//! starts the real program. A lock is freed when its holder exits, also on a
//! crash. Nothing here names a language: a command is a program plus the
//! argument prefixes that make it heavy.
//!
//! Gate priority: a heavy command run by a gate (the gate runner sets
//! [`relay_core::entorno::SLOT_GATE`] in the environment its phases
//! inherit) is served before any waiting dev command. A gate waiter leaves
//! a marker in the slot dir; while one lives, a dev waiter never takes the
//! last free slot. With no gate waiting, devs take every slot, so no dev
//! waits forever.
#![forbid(unsafe_code)]

use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// Set for the child of a slot holder: a heavy command that starts another
/// one (cargo test running cargo build) must not wait for a second slot.
pub const HELD_ENV: &str = relay_core::entorno::SLOT_HELD;

/// Whether this process runs a gate's heavy command: the gate runner sets
/// [`relay_core::entorno::SLOT_GATE`] for its phases, and the shim inherits
/// it. Any non-empty value counts.
#[must_use]
pub fn es_gate() -> bool {
    std::env::var_os(relay_core::entorno::SLOT_GATE).is_some_and(|v| !v.is_empty())
}

/// Whether `args` (after the program) start with one of the `prefijos`;
/// an empty prefix makes every call of the program heavy.
#[must_use]
pub fn es_pesado(prefijos: &[String], args: &[String]) -> bool {
    prefijos.iter().any(|p| {
        let partes: Vec<&str> = p.split_whitespace().collect();
        partes.len() <= args.len() && partes.iter().zip(args).all(|(a, b)| *a == b)
    })
}

/// Machine limit: `[resources] heavy_slots` of `<maquina>/config.toml`,
/// else half the cores (at least 1). `maquina` is the machine registry dir
/// ([`relay_core::entorno::agent_relay_dir`]: `AGENT_RELAY_DIR`, else
/// `~/.agent-relay`).
#[must_use]
pub fn limite_maquina(maquina: &Path) -> usize {
    let declarado = std::fs::read_to_string(maquina.join("config.toml"))
        .ok()
        .and_then(|t| t.parse::<toml::Table>().ok())
        .and_then(|t| t.get("resources")?.get("heavy_slots")?.as_integer())
        .and_then(|n| usize::try_from(n).ok())
        .filter(|n| *n > 0);
    declarado.unwrap_or_else(|| {
        std::thread::available_parallelism()
            .map(|n| n.get() / 2)
            .unwrap_or(1)
            .max(1)
    })
}

/// Directory of the machine's slot locks under the machine registry dir
/// `maquina` ([`relay_core::entorno::agent_relay_dir`]). Resolving it from
/// `HOME` instead ignored `AGENT_RELAY_DIR`, so a test suite pointed at a
/// scratch registry still took the real machine slot (TESTS-SIN-CASA-REAL).
#[must_use]
pub fn dir_ranuras(maquina: &Path) -> PathBuf {
    maquina.join("slots")
}

/// Whether any slot lock in `dir` is currently held by a live holder.
///
/// Each `slot-<n>.lock` is probed with a non-blocking exclusive lock: a
/// free slot takes the probe lock and releases it at once, a held slot
/// answers `WouldBlock`. A lock file that cannot even be opened cannot be
/// proven free, so it counts as held (fail closed — the caller keeps a
/// shared build cache that a holder may be writing right now).
#[must_use]
pub fn hay_titular(dir: &Path) -> bool {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return false;
    };
    for entry in rd.flatten() {
        let nombre = entry.file_name().to_string_lossy().into_owned();
        if !nombre.starts_with("slot-") || !nombre.ends_with(".lock") {
            continue;
        }
        let Ok(archivo) = OpenOptions::new().read(true).write(true).open(entry.path()) else {
            return true;
        };
        match archivo.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return true,
            Err(TryLockError::Error(_)) => return true,
        }
    }
    false
}

/// Prefix of a gate wait marker in the slot dir: `.espera-gate-<pid>-<n>`.
/// A gate waiter announces itself on entry and removes its marker on
/// acquisition, so dev waiters know to yield the last free slot.
const ESPERA_GATE: &str = ".espera-gate-";

/// Sequence disambiguating two gate waiters of one process.
static SECUENCIA_ESPERA: AtomicU64 = AtomicU64::new(0);

/// Pid of a wait marker name; `None` when the name carries no live shape.
fn pid_de_marca(nombre: &str) -> Option<i32> {
    let resto = nombre.strip_prefix(ESPERA_GATE)?;
    let (pid, _) = resto.split_once('-')?;
    pid.parse::<i32>().ok().filter(|p| *p > 0)
}

/// Removes the stale wait markers (dead pids) of `dir`.
fn barrer_marcas(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let nombre = entry.file_name().to_string_lossy().into_owned();
        if !nombre.starts_with(ESPERA_GATE) {
            continue;
        }
        if !pid_de_marca(&nombre).is_some_and(relay_core::proceso::viva) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Whether a live gate waiter announced itself in `dir`; stale markers of
/// dead pids are removed, so a crashed waiter never blocks a dev (fail
/// open — a pid reuse may yield one slot once, never a deadlock).
#[must_use]
fn hay_espera_gate(dir: &Path) -> bool {
    barrer_marcas(dir);
    let Ok(rd) = std::fs::read_dir(dir) else {
        return false;
    };
    rd.flatten()
        .any(|entry| entry.file_name().to_string_lossy().starts_with(ESPERA_GATE))
}

/// Announces this gate waiter in `dir`; the marker goes away on
/// acquisition. `None` when the dir cannot be written (the waiter still
/// waits, only without priority).
fn marcar_espera_gate(dir: &Path) -> Option<PathBuf> {
    barrer_marcas(dir);
    let ruta = dir.join(format!(
        "{ESPERA_GATE}{}-{n}",
        std::process::id(),
        n = SECUENCIA_ESPERA.fetch_add(1, Ordering::Relaxed),
    ));
    std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(&ruta, "").map(|()| ruta))
        .ok()
}

/// Free slots of `limite` in `dir`, probed without holding: a lock that
/// takes the probe lock at once is free, a held one answers `WouldBlock`.
fn libres(dir: &Path, limite: usize) -> usize {
    let mut n = 0;
    for indice in 0..limite.max(1) {
        let Ok(archivo) = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join(format!("slot-{indice}.lock")))
        else {
            continue;
        };
        if archivo.try_lock().is_ok() {
            n += 1;
        }
    }
    n
}

/// A held slot: its lock lives as long as this value (and the process).
#[derive(Debug)]
pub struct Ranura {
    _archivo: File,
    /// Index of the slot taken, `0..limite`.
    pub indice: usize,
}

/// Takes the first free slot of `limite` in `dir` without waiting: `None`
/// when every slot is taken (the caller gives up instead of queueing, e.g. a
/// precheck that lets the gate decide) or a gate is waiting for one (its
/// priority stands). Never announces a gate waiter: it holds a slot at once
/// or not at all.
#[must_use]
pub fn try_take_slot(dir: &Path, limite: usize) -> Option<Ranura> {
    if std::fs::create_dir_all(dir).is_err() {
        return None;
    }
    if hay_espera_gate(dir) {
        return None;
    }
    for indice in 0..limite.max(1) {
        let Ok(archivo) = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join(format!("slot-{indice}.lock")))
        else {
            continue;
        };
        if archivo.try_lock().is_ok() {
            return Some(Ranura {
                _archivo: archivo,
                indice,
            });
        }
    }
    None
}

/// Takes the first free slot of `limite` in `dir`; while all are taken it
/// calls `esperando` once and retries every `pausa`. Reads the gate marker
/// from the environment ([`es_gate`]).
pub fn take_slot(
    dir: &Path,
    limite: usize,
    pausa: Duration,
    esperando: &mut dyn FnMut(usize),
) -> std::io::Result<Ranura> {
    take_slot_como(dir, limite, es_gate(), pausa, esperando)
}

/// Takes a slot as a gate (`gate = true`) or as a dev. A gate waiter takes
/// the first free slot like before. A dev waiter yields while a live gate
/// waiter announced itself and at most one slot is free: the freed slot
/// goes to the gate first. With no gate waiting, devs take every slot, so
/// no dev waits forever; a crashed gate waiter leaves a stale marker that
/// the next scan removes.
pub fn take_slot_como(
    dir: &Path,
    limite: usize,
    gate: bool,
    pausa: Duration,
    esperando: &mut dyn FnMut(usize),
) -> std::io::Result<Ranura> {
    std::fs::create_dir_all(dir)?;
    let marca = if gate { marcar_espera_gate(dir) } else { None };
    let quitar_marca = || {
        if let Some(ruta) = &marca {
            let _ = std::fs::remove_file(ruta);
        }
    };
    let mut avisado = false;
    loop {
        if !gate && hay_espera_gate(dir) && libres(dir, limite) <= 1 {
            if !avisado {
                esperando(limite);
                avisado = true;
            }
            std::thread::sleep(pausa);
            continue;
        }
        for indice in 0..limite.max(1) {
            let archivo = match OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(dir.join(format!("slot-{indice}.lock")))
            {
                Ok(archivo) => archivo,
                Err(e) => {
                    quitar_marca();
                    return Err(e);
                }
            };
            match archivo.try_lock() {
                Ok(()) => {
                    quitar_marca();
                    return Ok(Ranura {
                        _archivo: archivo,
                        indice,
                    });
                }
                Err(TryLockError::WouldBlock) => {}
                Err(TryLockError::Error(e)) => {
                    quitar_marca();
                    return Err(e);
                }
            }
        }
        if !avisado {
            esperando(limite);
            avisado = true;
        }
        std::thread::sleep(pausa);
    }
}
