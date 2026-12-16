//! RESOURCES-SLOTS: heavy commands take a slot from one machine-wide limit.
//!
//! The project declares which commands are heavy (`[resources.heavy]`); the
//! core puts a shim for each declared program first on PATH, and the shim
//! runs `relay recursos slot`, which takes one of N file locks before it
//! starts the real program. A lock is freed when its holder exits, also on a
//! crash. Nothing here names a language: a command is a program plus the
//! argument prefixes that make it heavy.
//!
//! Gate and skill priority: a heavy command run by a gate (the gate runner
//! sets [`relay_core::entorno::SLOT_GATE`] in the environment its phases
//! inherit) or by a skill install ([`es_skill`]) is served before any
//! waiting dev command. A privileged waiter leaves a marker in the slot dir;
//! while one lives, a dev waiter never takes the last free slot. The quota
//! stays one: priority never adds a slot. With no privileged waiter around,
//! devs take every slot, so no dev waits forever.
//!
//! Waiters die with their launcher (SKILL-INSTALA-SIN-COLA): the wait loop
//! records [`relay_core::proceso::padre_id`] on entry and abandons the wait
//! with an `Interrupted` error when [`relay_core::proceso::huerfano`] says
//! the launcher is gone, instead of lingering (parent 1) and compiling over
//! the same directory.
#![forbid(unsafe_code)]

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// Set for the child of a slot holder: a heavy command that starts another
/// one (cargo test running cargo build) must not wait for a second slot.
pub const HELD_ENV: &str = "RELAY_SLOT_HELD";

/// Whether this process runs a gate's heavy command: the gate runner sets
/// [`relay_core::entorno::SLOT_GATE`] for its phases, and the shim inherits
/// it. Any non-empty value counts.
#[must_use]
pub fn es_gate() -> bool {
    std::env::var_os(relay_core::entorno::SLOT_GATE).is_some_and(|v| !v.is_empty())
}

/// Whether this process runs a skill install's heavy command: the skill
/// build runs with [`relay_core::entorno::SLOT_SKILL`] set, and the slot
/// queue serves it before any waiting dev command, like a gate. Any
/// non-empty value counts.
#[must_use]
pub fn es_skill() -> bool {
    std::env::var_os(relay_core::entorno::SLOT_SKILL).is_some_and(|v| !v.is_empty())
}

/// Who waits on a slot: privileged waiters (gate, skill) take the freed
/// slot before waiting devs; devs yield the last free slot while a
/// privileged waiter announced itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prioridad {
    /// Ordinary heavy command: yields while a privileged waiter lives.
    Dev,
    /// Gate phase: jumps the dev queue.
    Gate,
    /// Skill install: jumps the dev queue, like a gate.
    Skill,
}

impl Prioridad {
    /// Whether this waiter jumps the dev queue.
    #[must_use]
    fn privilegiada(self) -> bool {
        self != Prioridad::Dev
    }

    /// Marker prefix this waiter announces in the slot dir.
    #[must_use]
    fn marca(self) -> &'static str {
        match self {
            Prioridad::Dev => "",
            Prioridad::Gate => ESPERA_GATE,
            Prioridad::Skill => ESPERA_SKILL,
        }
    }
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

/// Prefix of a skill wait marker in the slot dir:
/// `.espera-skill-<pid>-<n>`. Same promise as [`ESPERA_GATE`]: while a skill
/// install waits, dev waiters yield the last free slot to it.
const ESPERA_SKILL: &str = ".espera-skill-";

/// Sequence disambiguating two privileged waiters of one process.
static SECUENCIA_ESPERA: AtomicU64 = AtomicU64::new(0);

/// Kind of a wait marker name; `None` for ordinary files.
fn clase_de_marca(nombre: &str) -> Option<Prioridad> {
    if nombre.starts_with(ESPERA_GATE) {
        Some(Prioridad::Gate)
    } else if nombre.starts_with(ESPERA_SKILL) {
        Some(Prioridad::Skill)
    } else {
        None
    }
}

/// Pid of a wait marker name; `None` when the name carries no live shape.
fn pid_de_marca(nombre: &str) -> Option<i32> {
    let resto = nombre
        .strip_prefix(ESPERA_GATE)
        .or_else(|| nombre.strip_prefix(ESPERA_SKILL))?;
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
        if clase_de_marca(&nombre).is_none() {
            continue;
        }
        if !pid_de_marca(&nombre).is_some_and(relay_core::proceso::viva) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Whether a live privileged waiter (gate or skill) announced itself in
/// `dir`; stale markers of dead pids are removed, so a crashed waiter never
/// blocks a dev (fail open — a pid reuse may yield one slot once, never a
/// deadlock).
#[must_use]
fn hay_espera_privilegiada(dir: &Path) -> bool {
    barrer_marcas(dir);
    let Ok(rd) = std::fs::read_dir(dir) else {
        return false;
    };
    rd.flatten()
        .any(|entry| clase_de_marca(&entry.file_name().to_string_lossy()).is_some())
}

/// Announces this privileged waiter in `dir`; the marker goes away on
/// acquisition or when the wait is abandoned. `None` when the dir cannot be
/// written (the waiter still waits, only without priority).
fn marcar_espera(dir: &Path, prioridad: Prioridad) -> Option<PathBuf> {
    barrer_marcas(dir);
    let ruta = dir.join(format!(
        "{}{}-{n}",
        prioridad.marca(),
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

/// Takes the first free slot of `limite` in `dir`; while all are taken it
/// calls `esperando` once and retries every `pausa`. Reads the privileged
/// marker from the environment ([`es_gate`], [`es_skill`]).
///
/// Abandons the wait with an `Interrupted` error when the launcher is gone
/// ([`relay_core::proceso::huerfano`]): the waiter dies instead of lingering
/// and running the heavy command without its launcher. Any other error is
/// fail-open territory (the caller runs without a slot).
pub fn take_slot(
    dir: &Path,
    limite: usize,
    pausa: Duration,
    esperando: &mut dyn FnMut(usize),
) -> std::io::Result<Ranura> {
    let prioridad = if es_gate() {
        Prioridad::Gate
    } else if es_skill() {
        Prioridad::Skill
    } else {
        Prioridad::Dev
    };
    take_slot_con_prioridad(dir, limite, prioridad, pausa, esperando)
}

/// Takes a slot as a gate (`gate = true`) or as a dev. A gate waiter takes
/// the first free slot like before. A dev waiter yields while a live
/// privileged waiter announced itself and at most one slot is free: the
/// freed slot goes to the privileged waiter first. With no privileged waiter
/// around, devs take every slot, so no dev waits forever; a crashed waiter
/// leaves a stale marker that the next scan sweeps.
pub fn take_slot_como(
    dir: &Path,
    limite: usize,
    gate: bool,
    pausa: Duration,
    esperando: &mut dyn FnMut(usize),
) -> std::io::Result<Ranura> {
    take_slot_con_prioridad(
        dir,
        limite,
        if gate {
            Prioridad::Gate
        } else {
            Prioridad::Dev
        },
        pausa,
        esperando,
    )
}

/// Takes a slot for a skill install: like a gate, it jumps the dev queue.
/// The quota stays one: priority never adds a slot.
pub fn take_slot_skill(
    dir: &Path,
    limite: usize,
    pausa: Duration,
    esperando: &mut dyn FnMut(usize),
) -> std::io::Result<Ranura> {
    take_slot_con_prioridad(dir, limite, Prioridad::Skill, pausa, esperando)
}

/// Takes a slot with an explicit priority: privileged waiters (gate, skill)
/// take the first free slot; a dev waiter yields while a live privileged
/// waiter announced itself and at most one slot is free.
///
/// The wait loop abandons with an `Interrupted` error when the launcher is
/// gone ([`relay_core::proceso::huerfano`]), so an orphaned waiter never
/// runs the heavy command.
pub fn take_slot_con_prioridad(
    dir: &Path,
    limite: usize,
    prioridad: Prioridad,
    pausa: Duration,
    esperando: &mut dyn FnMut(usize),
) -> std::io::Result<Ranura> {
    std::fs::create_dir_all(dir)?;
    let marca = if prioridad.privilegiada() {
        marcar_espera(dir, prioridad)
    } else {
        None
    };
    let quitar_marca = || {
        if let Some(ruta) = &marca {
            let _ = std::fs::remove_file(ruta);
        }
    };
    let lanzador = relay_core::proceso::padre_id();
    let huerfano = || lanzador.is_some_and(relay_core::proceso::huerfano);
    let mut avisado = false;
    loop {
        if huerfano() {
            quitar_marca();
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "slot wait abandoned: launcher gone",
            ));
        }
        if !prioridad.privilegiada() && hay_espera_privilegiada(dir) && libres(dir, limite) <= 1 {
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
