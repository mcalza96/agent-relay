//! RESOURCES-SLOTS: heavy commands take a slot from one machine-wide limit.
//!
//! The project declares which commands are heavy (`[resources.heavy]`); the
//! core puts a shim for each declared program first on PATH, and the shim
//! runs `relay recursos slot`, which takes one of N file locks before it
//! starts the real program. A lock is freed when its holder exits, also on a
//! crash. Nothing here names a language: a command is a program plus the
//! argument prefixes that make it heavy.
//!
//! Arrival order and gate priority: every waiter (gate or dev) announces
//! itself with a marker in the slot dir carrying its class, pid and arrival
//! time. A waiter takes a free slot only when the waiters ahead of it —
//! earlier arrivals of its own class, plus the higher class — are fewer
//! than the free slots, so a newcomer queues behind those already waiting.
//! A gate is served before waiting devs, except that a dev waiting at
//! least [`DEV_STARVATION_LIMIT`] goes before gates still waiting. With no
//! waiter ahead, any waiter takes a free slot, so nobody waits forever.
#![forbid(unsafe_code)]

use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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

/// `[resources] heavy_slots` of `<maquina>/config.toml`, when declared.
#[must_use]
pub fn limite_declarado(maquina: &Path) -> Option<usize> {
    std::fs::read_to_string(maquina.join("config.toml"))
        .ok()
        .and_then(|t| t.parse::<toml::Table>().ok())
        .and_then(|t| t.get("resources")?.get("heavy_slots")?.as_integer())
        .and_then(|n| usize::try_from(n).ok())
        .filter(|n| *n > 0)
}

/// Machine limit: `[resources] heavy_slots` of `<maquina>/config.toml`,
/// else half the cores (at least 1). `maquina` is the machine registry dir
/// ([`relay_core::entorno::agent_relay_dir`]: `AGENT_RELAY_DIR`, else
/// `~/.agent-relay`).
#[must_use]
pub fn limite_maquina(maquina: &Path) -> usize {
    limite_declarado(maquina).unwrap_or_else(|| {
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

/// How long a dev may wait before it goes ahead of waiting gates: gate
/// priority is bounded so back-to-back gates cannot starve devs forever.
pub const DEV_STARVATION_LIMIT: Duration = Duration::from_secs(10 * 60);

/// Prefix of a wait marker in the slot dir: `.espera-<class>-<pid>-<arrival_ms>-<n>`
/// for a gate (`class = gate`) or a dev (`class = dev`). The legacy gate shape
/// `.espera-gate-<pid>-<n>` (no arrival) still parses, sorted first.
const ESPERA_PREFIX: &str = ".espera-";

/// Sequence disambiguating two waiters of one process.
static SECUENCIA_ESPERA: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WaitClass {
    Gate,
    Dev,
}

impl WaitClass {
    fn label(self) -> &'static str {
        match self {
            WaitClass::Gate => "gate",
            WaitClass::Dev => "dev",
        }
    }
}

/// One announced waiter: its marker path, class, pid, arrival (epoch ms)
/// and the per-process sequence. `(arrival_ms, pid, seq)` is the total
/// arrival order every observer computes alike.
#[derive(Clone, Debug)]
struct WaitMarker {
    path: PathBuf,
    class: WaitClass,
    pid: i32,
    arrival_ms: u128,
    seq: u64,
}

impl WaitMarker {
    fn order_key(&self) -> (u128, i32, u64) {
        (self.arrival_ms, self.pid, self.seq)
    }

    fn is_aged(&self, now_ms: u128) -> bool {
        now_ms
            >= self
                .arrival_ms
                .saturating_add(DEV_STARVATION_LIMIT.as_millis())
    }
}

/// Milliseconds since the epoch of `t`; 0 for a time before it.
fn arrival_ms_of(t: SystemTime) -> u128 {
    t.duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/// Parses a wait marker name (current or legacy shape); `None` when the
/// name carries no waiter shape.
fn parse_wait_marker(nombre: &str, path: PathBuf) -> Option<WaitMarker> {
    let resto = nombre.strip_prefix(ESPERA_PREFIX)?;
    let (class, resto) = if let Some(r) = resto.strip_prefix("gate-") {
        (WaitClass::Gate, r)
    } else {
        let r = resto.strip_prefix("dev-")?;
        (WaitClass::Dev, r)
    };
    let partes: Vec<&str> = resto.split('-').collect();
    let (pid, arrival_ms, seq) = match partes.as_slice() {
        [pid, seq] => (pid.parse::<i32>().ok()?, 0, seq.parse::<u64>().ok()?),
        [pid, llegada, seq] => (
            pid.parse::<i32>().ok()?,
            llegada.parse::<u128>().ok()?,
            seq.parse::<u64>().ok()?,
        ),
        _ => return None,
    };
    if pid <= 0 {
        return None;
    }
    Some(WaitMarker {
        path,
        class,
        pid,
        arrival_ms,
        seq,
    })
}

/// Removes the stale wait markers (dead pids, or names with no waiter
/// shape) of `dir`.
fn barrer_marcas(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let nombre = entry.file_name().to_string_lossy().into_owned();
        if !nombre.starts_with(ESPERA_PREFIX) {
            continue;
        }
        let viva = parse_wait_marker(&nombre, entry.path())
            .is_some_and(|m| relay_core::proceso::viva(m.pid));
        if !viva {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Live wait markers of `dir` in arrival order; stale markers of dead pids
/// are removed first, so a crashed waiter never blocks anyone (fail open —
/// a pid reuse may yield one slot once, never a deadlock).
fn live_wait_markers(dir: &Path) -> Vec<WaitMarker> {
    barrer_marcas(dir);
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut markers: Vec<WaitMarker> = rd
        .flatten()
        .filter_map(|entry| {
            let nombre = entry.file_name().to_string_lossy().into_owned();
            parse_wait_marker(&nombre, entry.path())
        })
        .collect();
    markers.sort_by_key(WaitMarker::order_key);
    markers
}

/// Whether a live gate waiter announced itself in `dir`.
#[must_use]
fn hay_espera_gate(dir: &Path) -> bool {
    live_wait_markers(dir)
        .iter()
        .any(|m| m.class == WaitClass::Gate)
}

/// How many live waiters go ahead of `own` (itself a waiter of class
/// `gate`): earlier arrivals of its own class, waiting gates ahead of a
/// dev, and aged devs ahead of a gate. An unmarked waiter (`own = None`)
/// claims aged priority for nobody and ranks behind every marker.
fn count_waiters_ahead(
    markers: &[WaitMarker],
    own: Option<&WaitMarker>,
    gate: bool,
    now_ms: u128,
) -> usize {
    let own_name = own.and_then(|o| o.path.file_name());
    let is_own = |m: &WaitMarker| own_name == m.path.file_name();
    let before_own = |m: &WaitMarker| own.is_none_or(|o| m.order_key() < o.order_key());
    if gate {
        markers
            .iter()
            .filter(|m| !is_own(m))
            .filter(|m| match m.class {
                WaitClass::Dev => m.is_aged(now_ms),
                WaitClass::Gate => before_own(m),
            })
            .count()
    } else {
        let own_aged = own.is_some_and(|o| o.is_aged(now_ms));
        markers
            .iter()
            .filter(|m| !is_own(m))
            .filter(|m| match m.class {
                WaitClass::Gate => !own_aged,
                WaitClass::Dev => before_own(m),
            })
            .count()
    }
}

/// Announces this waiter in `dir` with its class and arrival; the marker
/// goes away on acquisition or on any error return. `None` when the dir
/// cannot be written (the waiter still waits, only without order).
fn write_wait_marker(dir: &Path, gate: bool, arrival: SystemTime) -> Option<WaitMarker> {
    barrer_marcas(dir);
    let class = if gate {
        WaitClass::Gate
    } else {
        WaitClass::Dev
    };
    let marker = WaitMarker {
        path: PathBuf::new(),
        class,
        pid: i32::try_from(std::process::id()).ok()?,
        arrival_ms: arrival_ms_of(arrival),
        seq: SECUENCIA_ESPERA.fetch_add(1, Ordering::Relaxed),
    };
    let path = dir.join(format!(
        "{ESPERA_PREFIX}{}-{pid}-{arrival_ms}-{seq}",
        class.label(),
        pid = marker.pid,
        arrival_ms = marker.arrival_ms,
        seq = marker.seq,
    ));
    std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(&path, ""))
        .ok()?;
    Some(WaitMarker { path, ..marker })
}

/// Free slots of `limite` in `dir`, probed without holding: a lock that
/// takes the probe lock at once is free, a held one answers `WouldBlock`.
/// An open or lock error propagates: silently counting the slot as taken
/// would leave the waiter's loop sleeping forever when no slot can open.
fn libres(dir: &Path, limite: usize) -> std::io::Result<usize> {
    let mut n = 0;
    for indice in 0..limite.max(1) {
        let archivo = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join(format!("slot-{indice}.lock")))?;
        match archivo.try_lock() {
            Ok(()) => n += 1,
            Err(TryLockError::WouldBlock) => {}
            Err(TryLockError::Error(e)) => return Err(e),
        }
    }
    Ok(n)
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

/// Takes a slot as a gate (`gate = true`) or as a dev. Every waiter
/// announces itself on entry (gate or dev, with its arrival) and takes a
/// free slot only when fewer waiters go ahead of it than slots are free
/// ([`count_waiters_ahead`]): within a class, arrival order rules, so a
/// newcomer never jumps the queue. Gate priority over devs stands, except
/// a dev waiting at least [`DEV_STARVATION_LIMIT`] goes before gates still
/// waiting. A stale marker of a dead pid is swept by the next scan; a
/// waiter whose marker cannot be written still waits, only without order.
/// The marker is removed on acquisition and on every error return.
pub fn take_slot_como(
    dir: &Path,
    limite: usize,
    gate: bool,
    pausa: Duration,
    esperando: &mut dyn FnMut(usize),
) -> std::io::Result<Ranura> {
    take_slot_since(dir, limite, gate, pausa, esperando, SystemTime::now())
}

/// [`take_slot_como`] with the arrival time fixed at entry (tests inject a
/// past arrival instead of waiting for the starvation limit in real time).
fn take_slot_since(
    dir: &Path,
    limite: usize,
    gate: bool,
    pausa: Duration,
    esperando: &mut dyn FnMut(usize),
    arrival: SystemTime,
) -> std::io::Result<Ranura> {
    std::fs::create_dir_all(dir)?;
    let own = write_wait_marker(dir, gate, arrival);
    let quitar_marca = || {
        if let Some(m) = &own {
            let _ = std::fs::remove_file(&m.path);
        }
    };
    let mut avisado = false;
    loop {
        let markers = live_wait_markers(dir);
        let ahead = count_waiters_ahead(
            &markers,
            own.as_ref(),
            gate,
            arrival_ms_of(SystemTime::now()),
        );
        let libres = match libres(dir, limite) {
            Ok(n) => n,
            Err(e) => {
                quitar_marca();
                return Err(e);
            }
        };
        if libres > ahead {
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
        }
        if !avisado {
            esperando(limite);
            avisado = true;
        }
        std::thread::sleep(pausa);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use std::time::Instant;

    fn wait_for_markers(dir: &Path, prefix: &str, n: usize) {
        let limite = Instant::now() + Duration::from_secs(10);
        loop {
            let found = std::fs::read_dir(dir)
                .map(|d| {
                    d.flatten()
                        .filter(|e| e.file_name().to_string_lossy().starts_with(prefix))
                        .count()
                })
                .unwrap_or(0);
            if found >= n {
                return;
            }
            assert!(
                Instant::now() < limite,
                "markers {prefix} never reached {n}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn run_dev_then_gate(dev_arrival: SystemTime) -> Vec<&'static str> {
        let dir = tempfile::tempdir().unwrap();
        let holder = take_slot_como(dir.path(), 1, false, Duration::from_millis(10), &mut |_| {
            panic!("the holder takes the free slot at once")
        })
        .unwrap();
        let ruta = dir.path().to_path_buf();
        let orden: Arc<Mutex<Vec<&'static str>>> = Arc::default();
        let orden_dev = Arc::clone(&orden);
        let dev = std::thread::spawn(move || {
            let r = take_slot_since(
                &ruta,
                1,
                false,
                Duration::from_millis(10),
                &mut |_| {},
                dev_arrival,
            )
            .unwrap();
            orden_dev.lock().unwrap().push("dev");
            drop(r);
        });
        wait_for_markers(dir.path(), ".espera-dev-", 1);
        let ruta = dir.path().to_path_buf();
        let orden_gate = Arc::clone(&orden);
        let gate = std::thread::spawn(move || {
            let r = take_slot_since(
                &ruta,
                1,
                true,
                Duration::from_millis(10),
                &mut |_| {},
                SystemTime::now(),
            )
            .unwrap();
            orden_gate.lock().unwrap().push("gate");
            drop(r);
        });
        std::thread::sleep(Duration::from_millis(200));
        drop(holder);
        dev.join().unwrap();
        gate.join().unwrap();
        let orden = orden.lock().unwrap().clone();
        orden
    }

    // A dev that already waited past DEV_STARVATION_LIMIT goes before a
    // gate still waiting; before the limit the gate keeps its priority.
    // Arrivals are injected, so no real limit wait happens.
    #[test]
    fn dev_past_the_starvation_limit_precedes_a_waiting_gate_and_a_recent_dev_does_not() {
        let aged = SystemTime::now() - (DEV_STARVATION_LIMIT + Duration::from_secs(60));
        assert_eq!(run_dev_then_gate(aged), ["dev", "gate"]);
        let recent = SystemTime::now() - Duration::from_secs(60);
        assert_eq!(run_dev_then_gate(recent), ["gate", "dev"]);
    }
}
