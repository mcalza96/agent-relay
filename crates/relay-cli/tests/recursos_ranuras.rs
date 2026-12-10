//! RESOURCES-SLOTS criteria 2 and 3 through the real binary.
//!
//! Criterion 2: a holder killed with SIGKILL frees its slot (the file lock
//! dies with the process), so the next heavy command proceeds instead of
//! waiting forever. Criterion 3: a non-heavy command runs straight through
//! even while the only slot is held.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

fn relay() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_relay"))
}

/// An isolated HOME whose machine limit is a single slot.
fn home_with_one_slot() -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(home.path().join(".agent-relay")).unwrap();
    std::fs::write(
        home.path().join(".agent-relay/config.toml"),
        "[resources]\nheavy_slots = 1\n",
    )
    .unwrap();
    home
}

/// A program the shim would wrap: `heavy burn` sleeps, anything else echoes.
fn heavy_program(dir: &Path) -> PathBuf {
    let heavy = dir.join("heavy");
    std::fs::write(&heavy, "#!/bin/sh\nsleep 60\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&heavy, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    heavy
}

/// `relay recursos slot <prefijos> -- <programa> [args...]` with the
/// experiment HOME, like the shim calls it.
fn slot(home: &Path, prefijos: &str, programa: &str, args: &[&str]) -> Command {
    let mut cmd = Command::new(relay());
    cmd.arg("recursos")
        .arg("slot")
        .arg(prefijos)
        .arg("--")
        .arg(programa)
        .args(args)
        .env("HOME", home);
    cmd
}

/// Wait until the holder created (and locked) the single slot file.
fn wait_for_lock(home: &Path) {
    let lock = home.join(".agent-relay/slots/slot-0.lock");
    let inicio = Instant::now();
    while !lock.is_file() {
        assert!(
            inicio.elapsed() < Duration::from_secs(15),
            "holder never took the slot"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_millis(500));
}

/// Wait up to `tope` for the child to exit; panic with `que` past it.
fn wait_exit(child: &mut Child, tope: Duration, que: &str) -> std::process::ExitStatus {
    let inicio = Instant::now();
    loop {
        if let Some(estado) = child.try_wait().unwrap() {
            return estado;
        }
        assert!(
            inicio.elapsed() < tope,
            "{que}: still running after {tope:?}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

// Criterion 2: killing the holder frees the slot for the next heavy command.
#[test]
fn a_killed_holder_frees_its_slot() {
    let home = home_with_one_slot();
    let dir = tempfile::tempdir().unwrap();
    let heavy = heavy_program(dir.path());
    let programa = heavy.to_string_lossy().into_owned();

    let mut holder = slot(home.path(), "burn", &programa, &["burn"])
        .spawn()
        .unwrap();
    wait_for_lock(home.path());
    holder.kill().unwrap();
    assert!(holder.wait().unwrap().code().is_none());

    let inicio = Instant::now();
    let mut next = slot(home.path(), "burn", "/bin/echo", &["burn"])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let estado = wait_exit(
        &mut next,
        Duration::from_secs(20),
        "the next heavy command waited for a dead holder",
    );
    assert!(estado.success());
    assert!(inicio.elapsed() < Duration::from_secs(20));
    let mut texto = String::new();
    use std::io::Read;
    next.stdout
        .take()
        .unwrap()
        .read_to_string(&mut texto)
        .unwrap();
    assert_eq!(texto.trim(), "burn");
    let _ = holder.kill();
}

// Criterion 3: a non-heavy command never waits, even with the slot taken.
#[test]
fn a_non_heavy_command_runs_while_the_slot_is_held() {
    let home = home_with_one_slot();
    let dir = tempfile::tempdir().unwrap();
    let heavy = heavy_program(dir.path());
    let programa = heavy.to_string_lossy().into_owned();

    let mut holder = slot(home.path(), "burn", &programa, &["burn"])
        .spawn()
        .unwrap();
    wait_for_lock(home.path());

    let inicio = Instant::now();
    let mut light = slot(home.path(), "burn", "/bin/echo", &["hola"])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let estado = wait_exit(
        &mut light,
        Duration::from_secs(10),
        "a non-heavy command must never wait for a slot",
    );
    assert!(estado.success());
    assert!(inicio.elapsed() < Duration::from_secs(10));
    let mut texto = String::new();
    use std::io::Read;
    light
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut texto)
        .unwrap();
    assert_eq!(texto.trim(), "hola");

    holder.kill().unwrap();
    let _ = holder.wait();
}
