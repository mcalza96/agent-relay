//! RESOURCES-SLOTS: heavy commands take a slot from one machine-wide limit.
//!
//! The project declares which commands are heavy (`[resources.heavy]`); the
//! core puts a shim for each declared program first on PATH, and the shim
//! runs `relay recursos slot`, which takes one of N file locks before it
//! starts the real program. A lock is freed when its holder exits, also on a
//! crash. Nothing here names a language: a command is a program plus the
//! argument prefixes that make it heavy.
#![forbid(unsafe_code)]

use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Set for the child of a slot holder: a heavy command that starts another
/// one (cargo test running cargo build) must not wait for a second slot.
pub const HELD_ENV: &str = "RELAY_SLOT_HELD";

/// Whether `args` (after the program) start with one of the `prefijos`;
/// an empty prefix makes every call of the program heavy.
#[must_use]
pub fn es_pesado(prefijos: &[String], args: &[String]) -> bool {
    prefijos.iter().any(|p| {
        let partes: Vec<&str> = p.split_whitespace().collect();
        partes.len() <= args.len() && partes.iter().zip(args).all(|(a, b)| *a == b)
    })
}

/// Machine limit: `[resources] heavy_slots` of `~/.agent-relay/config.toml`,
/// else half the cores (at least 1).
#[must_use]
pub fn limite_maquina(home: &Path) -> usize {
    let declarado = std::fs::read_to_string(home.join(".agent-relay/config.toml"))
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

/// Directory of the machine's slot locks.
#[must_use]
pub fn dir_ranuras(home: &Path) -> PathBuf {
    home.join(".agent-relay/slots")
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

/// A held slot: its lock lives as long as this value (and the process).
#[derive(Debug)]
pub struct Ranura {
    _archivo: File,
    /// Index of the slot taken, `0..limite`.
    pub indice: usize,
}

/// Takes the first free slot of `limite` in `dir`; while all are taken it
/// calls `esperando` once and retries every `pausa`.
pub fn take_slot(
    dir: &Path,
    limite: usize,
    pausa: Duration,
    esperando: &mut dyn FnMut(usize),
) -> std::io::Result<Ranura> {
    std::fs::create_dir_all(dir)?;
    let mut avisado = false;
    loop {
        for indice in 0..limite.max(1) {
            let archivo = OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(dir.join(format!("slot-{indice}.lock")))?;
            match archivo.try_lock() {
                Ok(()) => {
                    return Ok(Ranura {
                        _archivo: archivo,
                        indice,
                    })
                }
                Err(TryLockError::WouldBlock) => {}
                Err(TryLockError::Error(e)) => return Err(e),
            }
        }
        if !avisado {
            esperando(limite);
            avisado = true;
        }
        std::thread::sleep(pausa);
    }
}
