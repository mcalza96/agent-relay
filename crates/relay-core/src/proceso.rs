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
#[must_use]
pub fn viva(pid: i32) -> bool {
    if pid <= 0 {
        return false;
    }
    kill(Pid::from_raw(pid), None).is_ok()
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
    use super::soltar;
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
    fn reports_a_missing_binary() {
        let mut cmd = Command::new("/no/such/relay-fake-proceso");
        assert!(
            soltar(&mut cmd).is_err(),
            "a missing binary is an error, not a pid"
        );
    }
}
