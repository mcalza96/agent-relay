//! `proceso::responsable_propio`: on macOS the spawned agent answers for
//! itself to the privacy prompts (TCC), not its launcher, and the spawn
//! keeps everything a plain exec gives (environment, cwd, stdio, argv).
#![cfg(target_os = "macos")]
#![allow(unsafe_code, clippy::unwrap_used, clippy::expect_used)]

use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

extern "C" {
    fn responsibility_get_pid_responsible_for_pid(pid: libc::pid_t) -> libc::pid_t;
}

fn responsable(pid: u32) -> i32 {
    let pid = libc::pid_t::try_from(pid).unwrap();
    // SAFETY: a read-only libsystem query on a live pid.
    unsafe { responsibility_get_pid_responsible_for_pid(pid) }
}

#[test]
fn the_spawned_agent_answers_for_itself_and_keeps_env_cwd_and_stdio() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().canonicalize().unwrap();
    let mut cmd = Command::new("/bin/sh");
    cmd.args(["-c", "echo \"$MARCA\"; pwd; read _ || :"])
        .current_dir(&real)
        .env_clear()
        .env("MARCA", "dev-ok")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    cmd.process_group(0);
    relay_core::proceso::responsable_propio(&mut cmd, &[("MARCA".into(), "dev-ok".into())]);
    let mut hijo = cmd.spawn().expect("spawns");
    let pid = hijo.id();
    // Asked while the child waits on its stdin: it is still running.
    let suyo = responsable(pid);
    drop(hijo.stdin.take());
    let salida = hijo.wait_with_output().expect("waits");
    assert!(
        salida.status.success(),
        "{:?} {}",
        salida.status,
        String::from_utf8_lossy(&salida.stdout)
    );
    let texto = String::from_utf8_lossy(&salida.stdout);
    let lineas: Vec<&str> = texto.lines().collect();
    assert_eq!(lineas, ["dev-ok", real.to_str().unwrap()], "{texto}");
    assert_eq!(
        suyo,
        i32::try_from(pid).unwrap(),
        "the agent is its own responsible process"
    );
}

#[test]
fn without_it_the_child_answers_through_its_launcher() {
    // Under launchd with no responsible app above it (the gate drainer),
    // every process already answers for itself: there is no launcher to
    // answer through, so this case has nothing to show.
    if responsable(std::process::id()) == i32::try_from(std::process::id()).unwrap() {
        return;
    }
    let mut hijo = Command::new("/bin/sh")
        .args(["-c", "read _"])
        .stdin(Stdio::piped())
        .spawn()
        .expect("spawns");
    let suyo = responsable(hijo.id());
    drop(hijo.stdin.take());
    hijo.wait().unwrap();
    assert_ne!(suyo, i32::try_from(hijo.id()).unwrap());
}
