//! Process-tree termination (DEV-MUERE-ENTERO): killing only the PID
//! leaves its children orphaned (a `cargo test` in the background, the test
//! binary and the `relay` it spawns lived 13 h 50 after their dev died).
//! `terminar_arbol` walks the ppid table, so a grandchild in another process
//! group is still found, SIGTERMs everybody, then SIGKILLs whoever is still
//! alive past the grace period. `descartar --detener`, the watcher's cut and
//! `lanzar::terminar` share this one function.

#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use nix::sys::signal::{kill, Signal};
use nix::unistd::Pid;
use serde_json::Value;

/// Grace between SIGTERM and SIGKILL: short, so a hung harness is reaped
/// fast but a cooperative tree still dies cleanly.
pub const GRACIA: Duration = Duration::from_millis(1000);
/// Poll step while waiting for the tree to die.
const PASO: Duration = Duration::from_millis(50);
/// Bound on the wait after SIGKILL: no caller hangs on an unreaped zombie.
const LIMITE_KILL: Duration = Duration::from_secs(2);

fn senal(pid: i32, sig: Signal) {
    if pid > 0 {
        let _ = kill(Pid::from_raw(pid), sig);
    }
}

/// Whether `pid` still exists (zombies count as alive: their parent has not
/// reaped them yet, so the tree is not gone).
///
/// The one rule: `pid <= 0` is never alive (`kill(0)` would signal the
/// caller's own process group, so 0 always "exists"); `kill(pid, None)`
/// succeeding means alive; `EPERM` also means alive (the process exists,
/// it just belongs to another user); any other error means dead.
#[must_use]
pub fn viva(pid: i32) -> bool {
    if pid <= 0 {
        return false;
    }
    match kill(Pid::from_raw(pid), None) {
        Ok(()) => true,
        Err(nix::errno::Errno::EPERM) => true,
        Err(_) => false,
    }
}

/// [`viva`] for a `u64` pid; out of `i32` range reads as dead.
#[must_use]
pub fn viva_u64(pid: u64) -> bool {
    i32::try_from(pid).is_ok_and(viva)
}

/// [`viva`] for an `i64` pid; out of `i32` range reads as dead.
#[must_use]
pub fn viva_i64(pid: i64) -> bool {
    i32::try_from(pid).is_ok_and(viva)
}

/// Owner fields of a gate row, in the order the old readers used them.
/// The retry rules (`relay-gate/src/cola_reintento.rs::NO_HEREDA`) drop
/// exactly these entries by importing this constant.
pub const CAMPOS_DUENO: [&str; 2] = ["dueno", "drenador"];

/// Liveness of a gate row's recorded owners (NR-FILA-SIN-DUENO-UNICA): the
/// one rule for «this row has no live owner», shared by the gate step's
/// rescue and the panel instead of each writing its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Duenos {
    /// At least one recorded owner pid is still alive.
    Vivo,
    /// Every recorded owner pid is dead.
    Muertos,
    /// No owner pid recorded at all: missing or non-integer fields.
    SinPid,
}

/// Owner liveness of a gate row through [`viva_i64`]: any live recorded pid
/// reads [`Duenos::Vivo`]; integer pids all dead read [`Duenos::Muertos`];
/// no integer pid in [`CAMPOS_DUENO`] reads [`Duenos::SinPid`].
/// Non-integer fields are ignored, never evidence.
#[must_use]
pub fn duenos(fila: &Value) -> Duenos {
    let mut hay = false;
    for campo in CAMPOS_DUENO {
        let Some(pid) = fila.get(campo).and_then(Value::as_i64) else {
            continue;
        };
        let Ok(pid) = i32::try_from(pid) else {
            continue;
        };
        hay = true;
        if viva_i64(i64::from(pid)) {
            return Duenos::Vivo;
        }
    }
    if hay {
        Duenos::Muertos
    } else {
        Duenos::SinPid
    }
}

/// Live descendants of `raiz` from the process table (a ppid walk, so a
/// grandchild the harness moved to another process group is still found).
/// `raiz` itself is not included. Best-effort: an unreadable table reads as
/// an empty tree, like the gate runner's sweep.
#[must_use]
pub fn descendientes(raiz: i32) -> Vec<i32> {
    if raiz <= 0 {
        return Vec::new();
    }
    let salida = std::process::Command::new("ps")
        .args(["-A", "-o", "pid=", "-o", "ppid="])
        .output();
    let Ok(salida) = salida else {
        return Vec::new();
    };
    if !salida.status.success() {
        return Vec::new();
    }
    let mut hijos: HashMap<i32, Vec<i32>> = HashMap::new();
    for linea in String::from_utf8_lossy(&salida.stdout).lines() {
        let mut partes = linea.split_whitespace();
        let (Some(pid), Some(ppid)) = (partes.next(), partes.next()) else {
            continue;
        };
        let (Ok(pid), Ok(ppid)) = (pid.parse::<i32>(), ppid.parse::<i32>()) else {
            continue;
        };
        hijos.entry(ppid).or_default().push(pid);
    }
    let mut vistos: HashSet<i32> = HashSet::from([raiz]);
    let mut cola = vec![raiz];
    let mut arbol = Vec::new();
    while let Some(actual) = cola.pop() {
        if let Some(mas) = hijos.get(&actual) {
            for pid in mas {
                if vistos.insert(*pid) {
                    arbol.push(*pid);
                    cola.push(*pid);
                }
            }
        }
    }
    arbol
}

/// Ends the whole tree: SIGTERM to every descendant and the root, then
/// SIGKILL to whoever is still alive past [`GRACIA`]. A fresh scan each
/// round covers children spawned after the first signal. Never fails and
/// never blocks past the grace plus [`LIMITE_KILL`].
pub fn terminar_arbol(raiz: i32) {
    if raiz <= 0 {
        return;
    }
    for pid in descendientes(raiz) {
        senal(pid, Signal::SIGTERM);
    }
    senal(raiz, Signal::SIGTERM);
    let termino = Instant::now() + GRACIA;
    loop {
        std::thread::sleep(PASO);
        let mut vivos: Vec<i32> = descendientes(raiz)
            .into_iter()
            .filter(|pid| viva(*pid))
            .collect();
        if viva(raiz) {
            vivos.push(raiz);
        }
        if vivos.is_empty() {
            return;
        }
        if Instant::now() >= termino {
            for pid in &vivos {
                senal(*pid, Signal::SIGKILL);
            }
            let fin = Instant::now() + LIMITE_KILL;
            loop {
                std::thread::sleep(PASO);
                if vivos.iter().all(|pid| !viva(*pid)) {
                    return;
                }
                if Instant::now() >= fin {
                    return;
                }
            }
        }
        for pid in &vivos {
            senal(*pid, Signal::SIGTERM);
        }
    }
}

/// Own process CPU time (user + system) in whole milliseconds.
///
/// Unix reads `getrusage(RUSAGE_SELF)`; a failed call reads as `None`.
/// Other systems have no clock and read as `None`, so callers still
/// report wall time there.
#[cfg(unix)]
#[must_use]
pub fn cpu_propio_ms() -> Option<u64> {
    let uso = nix::sys::resource::getrusage(nix::sys::resource::UsageWho::RUSAGE_SELF).ok()?;
    let ms =
        |tv: nix::sys::time::TimeVal| tv.tv_sec() as f64 * 1000.0 + tv.tv_usec() as f64 / 1000.0;
    let total = ms(uso.user_time()) + ms(uso.system_time());
    if total <= 0.0 {
        return Some(0);
    }
    if total >= u64::MAX as f64 {
        return Some(u64::MAX);
    }
    Some(total as u64)
}

/// No CPU clock off unix: callers fall back to wall time.
#[cfg(not(unix))]
#[must_use]
pub fn cpu_propio_ms() -> Option<u64> {
    None
}

/// Detached child launch without zombies (MOTOR-EFICIENTE): hands the
/// spawned child to a thread that waits for it, so a finished child never
/// lingers as `<defunct>`. Spawn-side companion of [`terminar_arbol`],
/// which reaps from the kill side.
use std::io;
use std::process::Command;

/// Spawns `cmd` detached and returns the child pid.
///
/// A thread takes the [`Child`](std::process::Child) and waits for it, so
/// a finished child never lingers as a zombie. The caller keeps owning the
/// launch policy (stdio, process group, environment); this only owns the
/// wait.
pub fn soltar(cmd: &mut Command) -> io::Result<u32> {
    let mut hijo = cmd.spawn()?;
    let pid = hijo.id();
    std::thread::spawn(move || {
        let _ = hijo.wait();
    });
    Ok(pid)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::{cpu_propio_ms, duenos, soltar, viva, viva_i64, viva_u64, Duenos, CAMPOS_DUENO};
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    /// Whether `pid` still exists (`kill -0` semantics through the `kill`
    /// binary, so this needs no extra dependency).
    fn vivo(pid: u32) -> bool {
        Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|estado| estado.success())
    }

    #[test]
    fn reaps_the_finished_child() {
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", "exit 0"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let pid = soltar(&mut cmd).expect("spawn sh");
        assert!(pid > 0, "a detached child has a pid");
        let tope = Instant::now() + Duration::from_secs(2);
        while vivo(pid) {
            assert!(
                Instant::now() < tope,
                "child {pid} still around after 2s: zombie"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn nonpositive_pids_are_never_alive() {
        assert!(
            !viva(0),
            "pid 0 signals the caller's own group, not a process"
        );
        assert!(!viva(-1));
    }

    #[test]
    fn own_pid_is_alive() {
        let pid = i32::try_from(std::process::id()).expect("own pid fits i32");
        assert!(viva(pid));
        assert!(viva_u64(u64::try_from(pid).expect("pid fits u64")));
        assert!(viva_i64(i64::from(pid)));
    }

    #[test]
    fn pid_1_is_alive() {
        // launchd/init belongs to another user: EPERM still proves existence.
        assert!(viva(1));
    }

    #[test]
    fn a_pid_that_just_exited_is_dead() {
        let mut hijo = Command::new("/bin/sh")
            .args(["-c", "exit 0"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn sh");
        let pid = i32::try_from(hijo.id()).expect("child pid fits i32");
        hijo.wait().expect("wait sh");
        assert!(!viva(pid), "pid {pid} just exited and was reaped");
    }

    #[test]
    fn out_of_range_widths_are_dead() {
        assert!(!viva_u64(u64::MAX));
        assert!(!viva_i64(i64::MIN));
    }

    #[test]
    fn own_cpu_clock_is_available_and_monotonic() {
        let first = cpu_propio_ms();
        #[cfg(unix)]
        {
            let first = first.expect("unix reports own CPU time");
            let second = cpu_propio_ms().expect("unix reports own CPU time");
            assert!(
                second >= first,
                "own CPU time never runs backwards ({first} then {second})"
            );
        }
        #[cfg(not(unix))]
        {
            assert_eq!(first, None, "no CPU clock off unix");
        }
    }

    #[test]
    fn reports_a_missing_binary() {
        let mut cmd = Command::new("/no/such/relay-fake-proceso");
        assert!(
            soltar(&mut cmd).is_err(),
            "a missing binary is an error, not a pid"
        );
    }

    #[test]
    fn campos_dueno_son_los_dos_conocidos() {
        assert_eq!(CAMPOS_DUENO, ["dueno", "drenador"]);
    }

    #[test]
    fn dueno_vivo_es_vivo() {
        let vivo = i64::from(std::process::id());
        let fila = serde_json::json!({"dueno": vivo});
        assert_eq!(duenos(&fila), Duenos::Vivo);
    }

    #[test]
    fn todos_los_duenos_muertos_son_muertos() {
        let fila = serde_json::json!({"dueno": 999_999_999, "drenador": 999_999_998});
        assert_eq!(duenos(&fila), Duenos::Muertos);
    }

    #[test]
    fn sin_dueno_ni_drenador_es_sin_pid() {
        for fila in [
            serde_json::json!({}),
            serde_json::json!({"estado": "corriendo"}),
            serde_json::json!({"dueno": "abc", "drenador": 1.5}),
        ] {
            assert_eq!(duenos(&fila), Duenos::SinPid, "{fila}");
        }
    }

    #[test]
    fn un_dueno_vivo_entre_muertos_es_vivo() {
        let vivo = i64::from(std::process::id());
        let fila = serde_json::json!({"dueno": 999_999_999, "drenador": vivo});
        assert_eq!(duenos(&fila), Duenos::Vivo);
    }

    #[test]
    fn campo_no_entero_se_ignora() {
        let vivo = i64::from(std::process::id());
        let fila = serde_json::json!({"dueno": "no-un-pid", "drenador": vivo});
        assert_eq!(duenos(&fila), Duenos::Vivo);
        let fila = serde_json::json!({"dueno": "no-un-pid"});
        assert_eq!(duenos(&fila), Duenos::SinPid);
    }
}
