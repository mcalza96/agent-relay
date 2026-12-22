//! DEV-MUERE-ENTERO: killing one PID must end its whole tree.
//! A child with a grandchild in another process group still dies, and a
//! child that ignores SIGTERM dies by SIGKILL past the grace period.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::proceso::{terminar_arbol, viva, GRACIA};
#[cfg(unix)]
use std::process::Child;
use std::process::Command;
use std::time::{Duration, Instant};

/// Direct children of `pid`, from `pgrep` (no process-table twin in tests).
#[cfg(unix)]
fn hijos(pid: i32) -> Vec<i32> {
    let out = Command::new("pgrep")
        .arg("-P")
        .arg(pid.to_string())
        .output()
        .expect("pgrep");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.trim().parse().ok())
        .collect()
}

/// Spawns `sh -c script`; the caller reaps the child.
#[cfg(unix)]
fn spawn_shell(script: &str) -> Child {
    Command::new("sh")
        .arg("-c")
        .arg(script)
        .spawn()
        .expect("spawn sh")
}

/// Waits (bounded) for the child to show a descendant; returns its pid.
#[cfg(unix)]
fn await_descendant(child: &Child) -> i32 {
    let limite = Instant::now() + Duration::from_secs(5);
    loop {
        let pid = child.id() as i32;
        if let Some(&nieto) = hijos(pid).first() {
            return nieto;
        }
        assert!(Instant::now() < limite, "no grandchild appeared");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Waits (bounded) until `pid` is gone; fails when it outlives the bound.
fn await_gone(pid: i32) {
    let limite = Instant::now() + Duration::from_secs(5);
    while viva(pid) {
        assert!(Instant::now() < limite, "pid {pid} outlived the kill");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A child with a grandchild in another process group: `set -m` puts the
/// background `sleep` in its own group, so a group kill would miss it, but
/// the ppid walk still finds it. All three die.
///
/// Unix only: `pgrep`, job-control groups (`set -m`) and `sh` process
/// trees do not exist on Windows, where the tree kill itself is covered
/// by `proceso::pruebas::arbol_windows_se_lanza_consulta_y_mata`.
#[cfg(unix)]
#[test]
fn a_child_with_a_grandchild_in_another_group_all_die() {
    let mut child = spawn_shell("set -m; sleep 120 & wait");
    let raiz = child.id() as i32;
    let nieto = await_descendant(&child);
    assert_ne!(nieto, raiz);
    let _ = terminar_arbol(raiz);
    let _ = child.wait();
    await_gone(raiz);
    await_gone(nieto);
}

/// A child that ignores SIGTERM (`trap "" TERM` is inherited by `sleep`)
/// survives the term round and dies by SIGKILL past the grace period.
#[test]
fn a_child_that_ignores_sigterm_dies_by_sigkill_past_the_grace() {
    // Wait for the trap: a TERM sent before it is installed kills the
    // shell at once, and only an unreaped zombie would then look alive.
    let mut child = Command::new("sh")
        .arg("-c")
        .arg("trap '' TERM; echo listo; exec sleep 120")
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("spawn sh");
    let mut linea = String::new();
    std::io::BufRead::read_line(
        &mut std::io::BufReader::new(child.stdout.take().expect("stdout")),
        &mut linea,
    )
    .expect("reads the ready line");
    assert_eq!(linea.trim(), "listo");
    let raiz = child.id() as i32;
    let inicio = Instant::now();
    let _ = terminar_arbol(raiz);
    let transcurrido = inicio.elapsed();
    let _ = child.wait();
    await_gone(raiz);
    assert!(
        transcurrido >= GRACIA,
        "a term-proof child must outlive the grace period"
    );
}

/// Killing a pid that is already gone (or nonsense) is a silent no-op.
#[test]
fn killing_a_gone_or_invalid_pid_is_a_no_op() {
    let _ = terminar_arbol(0);
    let _ = terminar_arbol(-3);
    let _ = terminar_arbol(1 << 30);
}
