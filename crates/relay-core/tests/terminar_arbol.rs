//! `terminar_arbol` kills the whole tree, not just the pid (DEV-MUERE-ENTERO).
//!
//! A dev harness opens new process groups for its shells, so the tree walk
//! through the parent links must reach grandchildren that escaped the group.
#![allow(clippy::expect_used)]

use relay_core::proceso::terminar_arbol;
use std::io::BufRead;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

/// Whether `pid` answers to signal 0 (zombies do not count: the caller
/// reaps its own children first, orphans are reaped by init).
fn alive(pid: u32) -> bool {
    Command::new("kill")
        .args(["-0", &pid.to_string()])
        .output()
        .is_ok_and(|o| o.status.success())
}

/// True when every pid in `pids` stops answering within `plazo`.
fn gone(pids: &[u32], plazo: Duration) -> bool {
    let inicio = Instant::now();
    while inicio.elapsed() < plazo {
        if pids.iter().all(|p| !alive(*p)) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    pids.iter().all(|p| !alive(*p))
}

/// Best-effort cleanup so a failing test never leaks `sleep`s.
struct Rescue(Vec<u32>);

impl Drop for Rescue {
    fn drop(&mut self) {
        for pid in &self.0 {
            let _ = Command::new("kill")
                .args(["-9", &pid.to_string()])
                .output();
        }
    }
}

/// Spawns `sh -c <guion>` with piped stdout, returning the child and its
/// first `lineas` stdout lines (the script prints pids before blocking).
fn spawn_echoing(guion: &str, lineas: usize) -> (Child, Vec<u32>) {
    let mut hijo = Command::new("sh")
        .args(["-c", guion])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("spawn sh");
    let mut pids = Vec::new();
    if let Some(salida) = hijo.stdout.take() {
        for linea in std::io::BufReader::new(salida).lines().take(lineas).flatten() {
            if let Ok(pid) = linea.trim().parse::<u32>() {
                pids.push(pid);
            }
        }
    }
    (hijo, pids)
}

/// A parent shell, a direct child and a grandchild through an intermediate
/// shell, each background job in its own process group (`set -m`): killing
/// only the root's process group would spare them all.
#[test]
fn a_tree_with_a_reparented_grandchild_all_die() {
    let (mut hijo, otros) = spawn_echoing(
        "set -m; sh -c 'sleep 60 & echo $!; wait' & echo $!; sleep 60 & echo $!; wait",
        3,
    );
    let raiz = hijo.id();
    assert_eq!(otros.len(), 3, "the script prints every descendant");
    let _rescate = Rescue(std::iter::once(raiz).chain(otros.iter().copied()).collect());
    assert!(
        otros.iter().all(|p| alive(*p)),
        "precondition: whole tree alive"
    );

    let tocados = terminar_arbol(raiz);

    assert!(tocados.contains(&raiz), "the root is signalled");
    let _ = hijo.wait();
    let mut arbol = vec![raiz];
    arbol.extend_from_slice(&otros);
    assert!(
        gone(&arbol, Duration::from_secs(10)),
        "parent, child and regrouped grandchild die"
    );
}

/// A child ignoring SIGTERM must die through the SIGKILL escalation, after
/// the grace period (and not hang forever).
#[test]
fn a_child_ignoring_sigterm_dies_by_sigkill_after_the_grace() {
    let mut hijo = Command::new("sh")
        .args(["-c", "trap '' TERM; exec sleep 60"])
        .spawn()
        .expect("spawn sh");
    let raiz = hijo.id();
    let _rescate = Rescue(vec![raiz]);
    assert!(alive(raiz), "precondition: sleeper alive");

    let inicio = Instant::now();
    let tocados = terminar_arbol(raiz);
    let tardo = inicio.elapsed();

    assert!(tocados.contains(&raiz), "the root is signalled");
    let estado = hijo.wait().expect("reap the sleeper");
    assert!(!estado.success(), "the sleeper died by signal, not by exit");
    assert!(
        tardo >= Duration::from_secs(1),
        "SIGKILL waits out the SIGTERM grace ({tardo:?})"
    );
    assert!(
        tardo < Duration::from_secs(15),
        "the escalation never hangs ({tardo:?})"
    );
}

/// Unknown pids, init and the calling process itself are never touched.
#[test]
fn reserved_and_unknown_pids_are_left_alone() {
    assert!(terminar_arbol(1).is_empty(), "init is never signalled");
    assert!(
        terminar_arbol(std::process::id()).is_empty(),
        "suicide is refused"
    );
    assert!(
        terminar_arbol(u32::MAX - 7).is_empty(),
        "an unknown pid signals nothing"
    );
}
