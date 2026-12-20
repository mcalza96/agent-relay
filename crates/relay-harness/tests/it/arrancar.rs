//! Starting a CLI and letting go at its session id (RUST-91A-LANZADOR).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::Duration;

use relay_harness::arrancar::{arrancar, arrancar_con};
use relay_harness::lanzar_opencode::sesion_de_linea;

fn sh(script: &str) -> Vec<String> {
    vec!["sh".into(), "-c".into(), script.into(), "sh".into()]
}

#[test]
fn the_launcher_returns_at_the_session_id_while_the_dev_keeps_running() {
    let d = tempfile::tempdir().unwrap();
    let out = d.path().join("dev.out");
    let script = r#"echo '{"type":"x"}'; echo "{\"sessionID\":\"ses_$1\"}"; sleep 2; echo fin"#;
    let inicio = std::time::Instant::now();
    let (sid, pid) = arrancar(
        &sh(script),
        "p1",
        d.path(),
        &out,
        &[],
        &sesion_de_linea,
        Duration::from_secs(10),
    )
    .unwrap();
    assert_eq!(sid, "ses_p1");
    assert!(pid > 0, "the watcher gets the CLI pid");
    assert!(
        inicio.elapsed() < Duration::from_secs(2),
        "it does not wait for the dev"
    );
}

#[test]
fn a_session_known_from_the_argv_returns_at_spawn() {
    // grok prints its JSON only when the turn ends: the id is in its argv.
    let d = tempfile::tempdir().unwrap();
    let out = d.path().join("dev.out");
    let inicio = std::time::Instant::now();
    let (sid, pid) = arrancar_con(
        &sh("sleep 3; echo fin"),
        "p",
        d.path(),
        &out,
        &[],
        &sesion_de_linea,
        Some("0190-uuid"),
        Duration::from_secs(10),
    )
    .unwrap();
    assert_eq!(sid, "0190-uuid");
    assert!(pid > 0, "the watcher gets the CLI pid");
    assert!(
        inicio.elapsed() < Duration::from_secs(2),
        "it does not wait for the turn to end"
    );
}

#[test]
fn a_cli_that_ends_without_a_session_reports_its_output_and_code() {
    let d = tempfile::tempdir().unwrap();
    let out = d.path().join("dev.out");
    let fallo = arrancar(
        &sh("echo hola; echo 'rate limit' >&2; exit 3"),
        "p",
        d.path(),
        &out,
        &[],
        &sesion_de_linea,
        Duration::from_secs(10),
    )
    .unwrap_err();
    assert_eq!(
        (fallo.salida.as_str(), fallo.codigo),
        ("hola\nrate limit", Some(3))
    );
}

#[test]
fn the_project_env_reaches_the_dev_child() {
    let d = tempfile::tempdir().unwrap();
    let out = d.path().join("dev.out");
    let script = r#"echo "{\"sessionID\":\"ses_env\"}"; echo "VAL=$RELAY_PROYECTO_X"; sleep 2"#;
    let env = [("RELAY_PROYECTO_X".to_string(), "compartida".to_string())];
    let (sid, _) = arrancar(
        &sh(script),
        "p",
        d.path(),
        &out,
        &env,
        &sesion_de_linea,
        Duration::from_secs(10),
    )
    .unwrap();
    assert_eq!(sid, "ses_env");
    // The child keeps running after we return; wait for its line.
    let mut visto = String::new();
    for _ in 0..50 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        visto = std::fs::read_to_string(&out).unwrap_or_default();
        if visto.contains("VAL=") {
            break;
        }
    }
    assert!(visto.contains("VAL=compartida"), "{visto}");
}

#[test]
fn a_silent_cli_is_killed_at_the_limit() {
    let d = tempfile::tempdir().unwrap();
    let fallo = arrancar(
        &sh("sleep 30"),
        "p",
        d.path(),
        &d.path().join("o"),
        &[],
        &sesion_de_linea,
        Duration::from_millis(300),
    )
    .unwrap_err();
    assert!(fallo.salida.contains("no sessionID"), "{}", fallo.salida);
}

/// LANZAMIENTO-SIN-DEV: a silent wait is the service not answering, and the
/// failure says so instead of the engine inferring it 600 s later.
#[test]
fn a_silent_wait_reports_the_service_as_its_cause() {
    use relay_core::evento::CausaCaida;
    let d = tempfile::tempdir().unwrap();
    let fallo = arrancar(
        &sh("sleep 30"),
        "p",
        d.path(),
        &d.path().join("o"),
        &[],
        &sesion_de_linea,
        Duration::from_millis(300),
    )
    .unwrap_err();
    assert!(fallo.agotado);
    assert_eq!(fallo.causa(), CausaCaida::ServicioCaido);
}

/// LANZAMIENTO-SIN-DEV: a session printed by a process that already ended
/// opened and died without a first message: the failure keeps the session
/// and the exit code instead of trusting an id nobody will use.
#[test]
fn a_session_from_an_ended_process_reports_the_session_without_a_message() {
    use relay_core::evento::CausaCaida;
    let d = tempfile::tempdir().unwrap();
    let fallo = arrancar(
        &sh(r#"echo "{\"sessionID\":\"ses_efimera\"}"; exit 4"#),
        "p",
        d.path(),
        &d.path().join("o"),
        &[],
        &sesion_de_linea,
        Duration::from_secs(10),
    )
    .unwrap_err();
    assert_eq!(
        (fallo.sesion.as_deref(), fallo.codigo),
        (Some("ses_efimera"), Some(4))
    );
    assert_eq!(fallo.causa(), CausaCaida::SesionSinMensaje);
}

/// A released dev that ends is reaped: its pid stops answering as alive.
/// Without the reaper a long-lived launcher keeps it as a zombie, which
/// still answers `kill -0`, so its watcher never ends.
#[test]
fn a_released_dev_that_ends_is_reaped_not_left_a_zombie() {
    let d = tempfile::tempdir().unwrap();
    let out = d.path().join("dev.out");
    let (_, pid) = arrancar(
        // Still running when the launcher lets go (an exit before the id is
        // read gets reaped by the launcher's own `try_wait`).
        &sh(r#"echo "{\"sessionID\":\"ses_$1\"}"; sleep 0.5"#),
        "z1",
        d.path(),
        &out,
        &[],
        &sesion_de_linea,
        Duration::from_secs(10),
    )
    .unwrap();
    let inicio = std::time::Instant::now();
    while relay_core::proceso::viva_u64(u64::from(pid)) {
        assert!(
            inicio.elapsed() < Duration::from_secs(5),
            "pid {pid} still alive 5 s after the dev ended: a zombie"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// DEV-SIN-CREDENCIALES: the child starts clean. It sees only the given
/// env: a launcher variable (`CARGO_MANIFEST_DIR`, always set under cargo)
/// never leaks in, so neither does any launcher credential.
#[test]
fn the_child_inherits_only_the_given_env() {
    let d = tempfile::tempdir().unwrap();
    let out = d.path().join("dev.out");
    let script = r#"echo "{\"sessionID\":\"ses_aislado\"}"; env; sleep 2"#;
    let env = [("RELAY_AISLAMIENTO_X".to_string(), "solo-este".to_string())];
    let (sid, _) = arrancar(
        &sh(script),
        "p",
        d.path(),
        &out,
        &env,
        &sesion_de_linea,
        Duration::from_secs(10),
    )
    .unwrap();
    assert_eq!(sid, "ses_aislado");
    let mut visto = String::new();
    for _ in 0..50 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        visto = std::fs::read_to_string(&out).unwrap_or_default();
        if visto.contains("RELAY_AISLAMIENTO_X=solo-este") {
            break;
        }
    }
    assert!(visto.contains("RELAY_AISLAMIENTO_X=solo-este"), "{visto}");
    assert!(
        !visto.contains("CARGO_MANIFEST_DIR"),
        "the child starts clean: {visto}"
    );
    assert!(!visto.contains("GH_TOKEN"), "no launcher credential leaks");
}
/// The launched dev runs at niceness 10 and its children inherit it
/// (DEV-RECURSOS-ACOTADOS), read back through the process owner.
#[test]
#[cfg(unix)]
fn the_launched_dev_starts_at_niceness_ten_and_children_inherit() {
    use std::process::Command;
    let d = tempfile::tempdir().unwrap();
    let out = d.path().join("dev.out");
    let (_, pid) = arrancar(
        &sh(r#"echo "{\"sessionID\":\"ses_$1\"}"; sleep 30"#),
        "n1",
        d.path(),
        &out,
        &[],
        &sesion_de_linea,
        Duration::from_secs(10),
    )
    .unwrap();
    // Every live child of the dev: a later fork reads the same niceness.
    let tabla = relay_core::proceso::listar().expect("snapshot runs");
    let nice = |p: u32| {
        Command::new("ps")
            .args(["-o", "nice=", "-p", &p.to_string()])
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .and_then(|s| s.trim().parse::<i32>().ok())
    };
    let propio = nice(pid);
    let hijos: Vec<i32> = tabla
        .iter()
        .filter(|p| p.ppid == pid)
        .map(|p| nice(p.pid).unwrap_or(-99))
        .collect();
    let _ = Command::new("kill").arg(pid.to_string()).status();
    assert_eq!(
        propio,
        Some(10),
        "the dev harness process runs at niceness 10"
    );
    assert!(
        hijos.iter().all(|nice| *nice == 10),
        "every later fork inherits niceness 10: {tabla:?}"
    );
}
