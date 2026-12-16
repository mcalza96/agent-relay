//! RESOURCES-SLOTS criteria 2 and 3 through the real binary.
//!
//! Criterion 2: a holder killed with SIGKILL frees its slot (the file lock
//! dies with the process), so the next heavy command proceeds instead of
//! waiting forever. Criterion 3: a non-heavy command runs straight through
//! even while the only slot is held.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::os::unix::process::CommandExt;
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

/// `relay recursos slot <prefixes> -- <program> [args...]` with the
/// experiment HOME, like the shim calls it for a top-level heavy command:
/// any slot the test harness itself holds must not leak in, or the call
/// would (by design) skip its own slot as a nested one.
fn slot(home: &Path, prefixes: &str, program: &str, args: &[&str]) -> Command {
    let mut cmd = Command::new(relay());
    cmd.arg("recursos")
        .arg("slot")
        .arg(prefixes)
        .arg("--")
        .arg(program)
        .args(args)
        .env("HOME", home)
        .env("AGENT_RELAY_DIR", home.join(".agent-relay"))
        .env_remove(relay_gate::ranuras::HELD_ENV);
    cmd
}

/// Wait until the holder created (and locked) the single slot file.
fn wait_for_lock(home: &Path) {
    let lock = home.join(".agent-relay/slots/slot-0.lock");
    let start = Instant::now();
    while !lock.is_file() {
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "holder never took the slot"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_millis(500));
}

/// Wait up to `budget` for the child to exit; panic with `what` past it.
fn wait_exit(child: &mut Child, budget: Duration, what: &str) -> std::process::ExitStatus {
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        assert!(
            start.elapsed() < budget,
            "{what}: still running after {budget:?}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Spawn a holder in its own process group, so killing it also kills the
/// `sleep` it runs instead of orphaning it (an orphan is a LEAK).
fn spawn_holder(home: &Path, program: &str) -> Child {
    let mut cmd = slot(home, "burn", program, &["burn"]);
    // SAFETY: `setsid` only starts a new session in the forked child.
    unsafe {
        cmd.pre_exec(|| {
            nix::unistd::setsid()
                .map(|_| ())
                .map_err(|_| std::io::Error::new(std::io::ErrorKind::Unsupported, "setsid failed"))
        });
    }
    cmd.spawn().unwrap()
}

/// SIGKILL the whole holder group: relay and its `sleep` die together, the
/// file lock dies with relay, and nothing outlives the test.
fn kill_holder(child: &mut Child) {
    use nix::sys::signal::{killpg, Signal};
    let _ = killpg(
        nix::unistd::Pid::from_raw(child.id() as i32),
        Signal::SIGKILL,
    );
    let _ = child.wait();
}

// Criterion 2: killing the holder frees the slot for the next heavy command.
#[test]
fn a_killed_holder_frees_its_slot() {
    let home = home_with_one_slot();
    let dir = tempfile::tempdir().unwrap();
    let heavy = heavy_program(dir.path());
    let program = heavy.to_string_lossy().into_owned();

    let mut holder = spawn_holder(home.path(), &program);
    wait_for_lock(home.path());
    kill_holder(&mut holder);
    assert!(holder.wait().unwrap().code().is_none());

    let start = Instant::now();
    let mut next = slot(home.path(), "burn", "/bin/echo", &["burn"])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let status = wait_exit(
        &mut next,
        Duration::from_secs(20),
        "the next heavy command waited for a dead holder",
    );
    assert!(status.success());
    assert!(start.elapsed() < Duration::from_secs(20));
    let mut text = String::new();
    use std::io::Read;
    next.stdout
        .take()
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    assert_eq!(text.trim(), "burn");
}

// Criterion 3: a non-heavy command never waits, even with the slot taken.
#[test]
fn a_non_heavy_command_runs_while_the_slot_is_held() {
    let home = home_with_one_slot();
    let dir = tempfile::tempdir().unwrap();
    let heavy = heavy_program(dir.path());
    let program = heavy.to_string_lossy().into_owned();

    let mut holder = spawn_holder(home.path(), &program);
    wait_for_lock(home.path());

    let start = Instant::now();
    let mut light = slot(home.path(), "burn", "/bin/echo", &["hola"])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let status = wait_exit(
        &mut light,
        Duration::from_secs(10),
        "a non-heavy command must never wait for a slot",
    );
    assert!(status.success());
    assert!(start.elapsed() < Duration::from_secs(10));
    let mut text = String::new();
    use std::io::Read;
    light
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    assert_eq!(text.trim(), "hola");

    kill_holder(&mut holder);
}

// SKILL-INSTALA-SIN-COLA: killing the parent also kills the slot waiter.
// The waiter runs as a grandchild of a shell that spawns it and waits;
// SIGKILLing the shell reparents the waiter, which must abandon the wait
// instead of lingering (parent 1) and running the heavy command later.
#[test]
fn a_killed_parent_kills_its_slot_waiter() {
    let home = home_with_one_slot();
    let dir = tempfile::tempdir().unwrap();
    let heavy = heavy_program(dir.path());
    let program = heavy.to_string_lossy().into_owned();

    let mut holder = spawn_holder(home.path(), &program);
    wait_for_lock(home.path());

    let relay_bin = relay().to_string_lossy().into_owned();
    let home_s = home.path().to_string_lossy().into_owned();
    let pid_file = dir.path().join("waiter.pid");
    let err_file = dir.path().join("waiter.err");
    let script = dir.path().join("parent.sh");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\nHOME=\"{home_s}\" \"{relay_bin}\" recursos slot burn -- \"{program}\" burn 2>\"{err}\" & echo $! > \"{pid}\"\nwait\n",
            err = err_file.to_string_lossy(),
            pid = pid_file.to_string_lossy(),
        ),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let mut parent = Command::new(&script)
        .env("HOME", home.path())
        .env_remove(relay_gate::ranuras::HELD_ENV)
        .spawn()
        .unwrap();

    // Wait until the waiter announced it is waiting for the slot.
    let start = Instant::now();
    let waiter_pid: u32 = loop {
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "the waiter never announced its wait"
        );
        let waiting = std::fs::read_to_string(&err_file)
            .map(|t| t.contains("esperando una ranura"))
            .unwrap_or(false);
        if let (true, Ok(pid)) = (
            waiting,
            std::fs::read_to_string(&pid_file)
                .unwrap_or_default()
                .trim()
                .parse::<u32>(),
        ) {
            if pid > 0 {
                break pid;
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    };

    // Killing the parent reparents the waiter: it must abandon the wait.
    use nix::sys::signal::{kill, Signal};
    kill(
        nix::unistd::Pid::from_raw(parent.id() as i32),
        Signal::SIGKILL,
    )
    .unwrap();
    let _ = parent.wait();
    let start = Instant::now();
    while relay_core::proceso::viva(waiter_pid as i32) {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "the slot waiter survived its launcher: orphan"
        );
        std::thread::sleep(Duration::from_millis(100));
    }

    // Cleanup: the abandoned waiter never ran the sleeper, but a failure
    // above must not leak it either.
    relay_core::proceso::terminar_arbol(waiter_pid as i32);
    kill_holder(&mut holder);
}
