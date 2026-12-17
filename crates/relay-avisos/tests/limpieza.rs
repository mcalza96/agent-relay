//! Worktree process cleanup (native port of the Python
//! `terminar_procesos_worktree` in `scripts/wakeup/wake_loop.py`):
//! a process whose cwd sits in the finished dev's worktree gets TERM
//! (then KILL), every step lands in `.wakes.log`, and an invalid
//! directory is logged without touching anything.

#![allow(clippy::expect_used)]

use std::process::Command;

use tempfile::TempDir;

/// Spawns `sleep` with its cwd in `dir`, orphaned like a dev process
/// (never a child of the test process, so no zombie can fake survival);
/// returns its pid.
fn spawn_sleep_in(dir: &std::path::Path) -> i64 {
    let salida = Command::new("sh")
        .arg("-c")
        .arg("sleep 60 >/dev/null 2>&1 & echo $!")
        .current_dir(dir)
        .stdin(std::process::Stdio::null())
        .output()
        .expect("sh spawns");
    String::from_utf8_lossy(&salida.stdout)
        .trim()
        .parse::<i64>()
        .expect("sleep pid")
}

/// Whether `pid` still answers `kill 0` (a zombie would too: orphans die clean).
fn alive(pid: i64) -> bool {
    Command::new("kill")
        .arg("-0")
        .arg(pid.to_string())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn wakes_log(root: &std::path::Path) -> String {
    std::fs::read_to_string(root.join(".wakes.log")).unwrap_or_default()
}

// Unix only: the orphan is spawned through `sh` and its pid read from
// `$!` (a bash pid, not a Windows process id), and probed with `kill -0`.
#[cfg(unix)]
#[test]
fn a_process_with_cwd_in_the_worktree_is_terminated_and_logged() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path().join("inbox");
    let worktree = tmp.path().join("wt-1");
    std::fs::create_dir_all(&root).expect("root");
    std::fs::create_dir_all(&worktree).expect("worktree");

    let pid = spawn_sleep_in(&worktree);
    assert!(alive(pid), "sleep {pid} never started");
    // Give lsof a moment to see the orphan's cwd.
    std::thread::sleep(std::time::Duration::from_millis(300));

    relay_avisos::limpieza::limpiar(
        &root,
        "PM-x",
        "ses-1",
        Some(worktree.to_str().expect("utf8 dir")),
        "2026-12-12 10:00 +0000",
    );

    assert!(!alive(pid), "sleep {pid} survived the cleanup");
    let log = wakes_log(&root);
    assert!(
        log.contains(&format!(
            "2026-12-12 10:00 +0000 PM-x limpieza ses-1: terminado {pid} (cwd en worktree)"
        )),
        "missing termination line in .wakes.log:\n{log}"
    );
}

#[test]
fn invalid_or_absent_directory_logs_once_or_never() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path().join("inbox");
    std::fs::create_dir_all(&root).expect("root");

    // Relative directory: logged as invalid, nothing touched.
    relay_avisos::limpieza::limpiar(&root, "PM-x", "ses-1", Some("relative/dir"), "t0");
    let log = wakes_log(&root);
    assert!(
        log.contains("t0 PM-x limpieza falló ses-1: directorio inválido"),
        "{log}"
    );

    // Absent directory: pure no-op (no new line).
    relay_avisos::limpieza::limpiar(&root, "PM-x", "ses-1", None, "t1");
    relay_avisos::limpieza::limpiar(&root, "PM-x", "ses-1", Some(""), "t2");
    let log = wakes_log(&root);
    assert!(!log.contains("t1") && !log.contains("t2"), "{log}");
}
