//! Starting a CLI and letting go at its session id (RUST-91A-LANZADOR).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::Duration;

use relay_harness::arrancar::arrancar;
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
