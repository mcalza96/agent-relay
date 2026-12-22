//! SESION-DETENER-AL-CERRAR: the receipt's harness picks how a session stops.
//! The claude binary is a shell double that records its argv: no real process.

// The double is a `#!/bin/sh` script; Windows has no `sh` (WIN-CI-BLOQUEANTE).
// The stop primitive itself is covered on Windows by relay-core's cfg tests.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::proceso::{Detencion, Fuente};
use relay_harness::fabrica::detener_con;

/// Shell double: logs `stop`, answers `agents --json` with `agentes`, exits
/// with `codigo`.
fn doble_con(codigo: i32, agentes: &str) -> (tempfile::TempDir, String, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("argv.log");
    let bin = dir.path().join("claude");
    std::fs::write(
        &bin,
        format!(
            "#!/bin/sh\n\
             if [ \"$1\" = \"stop\" ]; then echo \"$@\" >> '{}'; fi\n\
             if [ \"$1\" = \"agents\" ]; then printf '%s' '{}'; fi\n\
             exit {codigo}\n",
            log.display(),
            agentes
        ),
    )
    .unwrap();
    relay_core::fs::make_executable(&bin).unwrap();
    let ruta = bin.to_string_lossy().to_string();
    (dir, ruta, log)
}

fn doble(codigo: i32) -> (tempfile::TempDir, String, std::path::PathBuf) {
    doble_con(codigo, "[]")
}

#[test]
fn claude_receipt_runs_stop_with_the_short_session_id() {
    let (_d, bin, log) = doble(0);
    let r = detener_con(
        "claude",
        &bin,
        "c8563b52-cb63-4878-a4d7-fc3910f4d0de",
        "P-1",
        None,
    );
    assert_eq!(r, Detencion::Probada(Fuente::Ausente), "{r:?}");
    assert_eq!(
        std::fs::read_to_string(log).unwrap().trim(),
        "stop c8563b52"
    );
}

/// The stop command succeeding is not proof: the session still listed after
/// it is `SinPrueba`, never a false success.
#[test]
fn claude_stop_with_the_session_still_listed_is_sin_prueba() {
    let (_d, bin, _log) = doble_con(0, r#"[{"id":"c8563b52","sessionId":"c8563b52-cb63-4878"}]"#);
    let r = detener_con("claude", &bin, "c8563b52-cb63-4878", "P-1", None);
    let Detencion::SinPrueba(razon) = r else {
        panic!("se esperaba SinPrueba, llegó {r:?}");
    };
    assert!(razon.contains("sigue"), "{razon}");
}

/// An unreadable `agents --json` cannot prove absence either.
#[test]
fn claude_stop_without_a_readable_agent_list_is_sin_prueba() {
    let (_d, bin, _log) = doble_con(0, "no es json");
    let r = detener_con("claude", &bin, "c8563b52-cb63", "P-1", None);
    assert!(matches!(r, Detencion::SinPrueba(_)), "{r:?}");
}

#[test]
fn claude_stop_failure_is_reported() {
    let (_d, bin, _log) = doble(3);
    let r = detener_con("claude", &bin, "c8563b52-cb63", "P-1", None);
    let Detencion::SinPrueba(razon) = r else {
        panic!("se esperaba SinPrueba, llegó {r:?}");
    };
    assert!(razon.contains("stop c8563b52"), "{razon}");
}

/// Without a pid snapshot there is nothing a CLI harness can stop: the
/// reason gives the real exit (by hand, discard without `--detener`), never
/// a retry that cannot work.
#[test]
fn codex_and_grok_without_a_pid_snapshot_say_the_real_exit() {
    let (_d, bin, log) = doble(0);
    for harness in ["codex", "grok"] {
        let r = detener_con(harness, &bin, "sesion-1", "P-1", None);
        let Detencion::SinPrueba(razon) = r else {
            panic!("se esperaba SinPrueba, llegó {r:?}");
        };
        assert!(razon.contains("a mano"), "{razon}");
        assert!(razon.contains("sin --detener"), "{razon}");
        assert!(!razon.contains("repite"), "{razon}");
        assert!(!log.exists());
    }
}

/// With the receipt's pid snapshot the tree is stopped and its absence
/// verified: a real child stands in for the dev process.
#[test]
fn codex_and_grok_with_a_pid_snapshot_stop_that_tree() {
    let (_d, bin, _log) = doble(0);
    for harness in ["codex", "grok"] {
        let mut hijo = std::process::Command::new("sleep")
            .arg("120")
            .spawn()
            .expect("spawn sleep");
        let pid = hijo.id();
        let inicio = relay_core::proceso::inicio(pid).expect("start time");
        let r = detener_con(harness, &bin, "sesion-1", "P-1", Some((pid, inicio)));
        assert!(r.es_probada(), "{harness}: {r:?}");
        let _ = hijo.wait();
        assert!(
            !relay_core::proceso::viva_u64(u64::from(pid)),
            "{harness}: {pid} sigue vivo"
        );
    }
}

#[test]
fn unknown_harness_is_not_guessed() {
    let (_d, bin, log) = doble(0);
    let r = detener_con("otro", &bin, "s", "P-1", None);
    assert!(r
        .razon()
        .unwrap()
        .contains("el harness otro no soporta interrumpir"));
    assert!(!log.exists());
}

#[test]
fn opencode_receipt_does_not_run_the_claude_binary() {
    let (_d, bin, log) = doble(0);
    // No session and a mark no process carries: opencode's primitive stops
    // nothing and never calls the real `opencode` CLI. A real call against
    // a busy service makes opencode restart it, killing every live dev.
    let _ = detener_con("opencode", &bin, "", "P-ninguno", None);
    assert!(!log.exists());
}
