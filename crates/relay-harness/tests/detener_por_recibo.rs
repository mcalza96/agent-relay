//! SESION-DETENER-AL-CERRAR: the receipt's harness picks how a session stops.
//! The claude binary is a shell double that records its argv: no real process.

// The double is a `#!/bin/sh` script; Windows has no `sh` (WIN-CI-BLOQUEANTE).
// The stop primitive itself is covered on Windows by relay-core's cfg tests.
#![cfg(unix)]

use relay_harness::fabrica::detener_con;

fn doble(codigo: i32) -> (tempfile::TempDir, String, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("argv.log");
    let bin = dir.path().join("claude");
    std::fs::write(
        &bin,
        format!(
            "#!/bin/sh\necho \"$@\" >> '{}'\nexit {codigo}\n",
            log.display()
        ),
    )
    .unwrap();
    relay_core::fs::make_executable(&bin).unwrap();
    let ruta = bin.to_string_lossy().to_string();
    (dir, ruta, log)
}

#[test]
fn claude_receipt_runs_stop_with_the_short_session_id() {
    let (_d, bin, log) = doble(0);
    let r = detener_con(
        "claude",
        &bin,
        "c8563b52-cb63-4878-a4d7-fc3910f4d0de",
        "P-1",
    );
    assert_eq!(r, Ok(()));
    assert_eq!(
        std::fs::read_to_string(log).unwrap().trim(),
        "stop c8563b52"
    );
}

#[test]
fn claude_stop_failure_is_reported() {
    let (_d, bin, _log) = doble(3);
    let r = detener_con("claude", &bin, "c8563b52-cb63", "P-1");
    assert!(r.unwrap_err().contains("stop c8563b52"));
}

#[test]
fn codex_receipt_stops_nothing_and_says_why() {
    let (_d, bin, log) = doble(0);
    let r = detener_con("codex", &bin, "thread-1", "P-1");
    assert!(r.unwrap_err().contains("no soporta interrumpir"));
    assert!(!log.exists());
}

#[test]
fn grok_receipt_stops_nothing_and_says_why() {
    let (_d, bin, log) = doble(0);
    let r = detener_con("grok", &bin, "0190-sesion", "P-1");
    assert!(r.unwrap_err().contains("no soporta interrumpir"));
    assert!(!log.exists());
}

#[test]
fn unknown_harness_is_not_guessed() {
    let (_d, bin, log) = doble(0);
    let r = detener_con("otro", &bin, "s", "P-1");
    assert!(r
        .unwrap_err()
        .contains("el harness otro no soporta interrumpir"));
    assert!(!log.exists());
}

#[test]
fn opencode_receipt_does_not_run_the_claude_binary() {
    let (_d, bin, log) = doble(0);
    // No session and a mark no process carries: opencode's primitive stops
    // nothing and never calls the real `opencode` CLI. A real call against
    // a busy service makes opencode restart it, killing every live dev.
    let _ = detener_con("opencode", &bin, "", "P-ninguno");
    assert!(!log.exists());
}
