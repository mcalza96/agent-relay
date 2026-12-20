//! ORCA-ADAPTER: a dev launched on a surface runs the same argv in a
//! visible tab, the launcher still reads its session from the stdout log,
//! an unavailable surface falls back to the direct launch, and the stop
//! closes the stored tab. The `orca` CLI is a `sh` double that records its
//! argv and answers the JSON shapes the real one prints.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;
use std::time::Duration;

use relay_harness::arrancar::arrancar_en;
use relay_harness::lanzar_opencode::sesion_de_linea;
use relay_harness::superficie::{asegurar_vista, envolver_orca, guion, Orca};
use relay_harness::testkit::orca_falso;

fn sh(script: &str) -> Vec<String> {
    vec!["sh".into(), "-c".into(), script.into(), "sh".into()]
}

fn lineas(log: &Path) -> Vec<String> {
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

/// (a) The wrapping: `terminal create` in the dev worktree, titled with
/// the pedido, running a script that holds the env assignment and the argv
/// with the prompt; quotes, spaces, `$` and newlines survive the shell.
#[test]
fn the_wrapped_command_keeps_env_argv_and_an_awkward_prompt_intact() {
    let d = tempfile::tempdir().unwrap();
    let wt = d.path().join("wt");
    std::fs::create_dir_all(&wt).unwrap();
    let argv = envolver_orca("orca", &wt, "dev T-1 [P-1]", "exec /bin/sh '/q/P-1.sh'");
    assert_eq!(
        argv,
        [
            "orca",
            "terminal",
            "create",
            "--worktree",
            &format!("path:{}", wt.display()),
            "--title",
            "dev T-1 [P-1]",
            "--command",
            "exec /bin/sh '/q/P-1.sh'",
            "--json"
        ]
    );
    let prompt = "it's \"quoted\" $HOME `uname` and  spaces\nsecond line";
    let out = d.path().join("P-1.out");
    let err = d.path().join("P-1.err");
    let cmd =
        sh(r#"printf 'BUZON=%s\n' "$AGENT_RELAY_BUZON"; printf '%s' "$1" > "$PWD/prompt.txt""#);
    let env = [("AGENT_RELAY_BUZON".to_string(), "dev-T-1".to_string())];
    let texto = guion(&cmd, prompt, &env, &wt, &out, &err);
    assert!(texto.contains("AGENT_RELAY_BUZON=dev-T-1"), "{texto}");
    assert!(texto.contains("env -i"), "the child starts clean: {texto}");
    let script = d.path().join("P-1.sh");
    std::fs::write(&script, &texto).unwrap();
    let estado = std::process::Command::new("/bin/sh")
        .arg(&script)
        .env("HOME", "/expanded-home")
        .status()
        .unwrap();
    assert!(estado.success());
    assert_eq!(
        std::fs::read_to_string(wt.join("prompt.txt")).unwrap(),
        prompt
    );
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "BUZON=dev-T-1\n");
}

/// The launch through a surface: the tab runs the dev, its stdout reaches
/// the log the launcher tails, and the receipt record names the tab.
#[test]
fn a_dev_on_the_surface_yields_its_session_and_the_tab_record() {
    let d = tempfile::tempdir().unwrap();
    let (bin, log) = orca_falso(d.path(), false);
    let orca = Orca::en(&bin.to_string_lossy());
    let out = d.path().join("P-2.out");
    let arrancado = arrancar_en(
        Some(&orca),
        "dev T-2 [P-2]",
        &sh(r#"echo "{\"sessionID\":\"ses_$1\"}"; sleep 2"#),
        "p2",
        d.path(),
        &out,
        &[],
        &sesion_de_linea,
        None,
        Duration::from_secs(10),
    )
    .unwrap();
    assert_eq!(arrancado.sid, "ses_p2");
    assert!(arrancado.pid > 0);
    assert_eq!(
        arrancado.superficie,
        Some(serde_json::json!({"nombre": "orca", "handle": "term_prueba"}))
    );
    let argv = lineas(&log);
    let create = argv
        .iter()
        .position(|l| l == "create")
        .expect("terminal create");
    assert_eq!(argv[create - 1], "terminal");
    assert!(
        argv.contains(&format!("path:{}", d.path().display())),
        "{argv:?}"
    );
    assert!(argv.contains(&"dev T-2 [P-2]".to_string()), "{argv:?}");
    assert!(
        argv.iter()
            .any(|l| l.starts_with("exec /bin/sh ") && l.contains("P-2.sh")),
        "the tab runs the pedido's script: {argv:?}"
    );
}

/// (b) Without a surface the launch is today's: no surface record and the
/// session comes from the direct child.
#[test]
fn without_a_surface_the_launch_is_direct() {
    let d = tempfile::tempdir().unwrap();
    let arrancado = arrancar_en(
        None,
        "dev T-3 [P-3]",
        &sh(r#"echo "{\"sessionID\":\"ses_$1\"}"; sleep 1"#),
        "p3",
        d.path(),
        &d.path().join("P-3.out"),
        &[],
        &sesion_de_linea,
        None,
        Duration::from_secs(10),
    )
    .unwrap();
    assert_eq!(arrancado.sid, "ses_p3");
    assert_eq!(arrancado.superficie, None);
    assert!(!relay_harness::superficie::ruta_guion(&d.path().join("P-3.out")).exists());
}

/// (c) Orca unavailable (missing CLI, or `orca status` failing): fail open
/// to the direct launch, and nothing but `status` is asked of it.
#[test]
fn an_unavailable_surface_falls_back_to_the_direct_launch() {
    let d = tempfile::tempdir().unwrap();
    let (bin, log) = orca_falso(d.path(), true);
    for orca in [
        Orca::en("/nonexistent/orca"),
        Orca::en(&bin.to_string_lossy()),
    ] {
        let arrancado = arrancar_en(
            Some(&orca),
            "dev T-4 [P-4]",
            &sh(r#"echo "{\"sessionID\":\"ses_$1\"}"; sleep 1"#),
            "p4",
            d.path(),
            &d.path().join("P-4.out"),
            &[],
            &sesion_de_linea,
            None,
            Duration::from_secs(10),
        )
        .unwrap();
        assert_eq!(arrancado.sid, "ses_p4");
        assert_eq!(arrancado.superficie, None, "launched directly");
    }
    assert_eq!(lineas(&log), ["---", "status", "--json"]);
}

/// (e) The stop closes the tab the receipt stored: the receipt record goes
/// through the port's name map to the `orca` on `PATH`. A record naming no
/// known surface asks nothing.
#[test]
fn the_stop_closes_the_stored_tab() {
    let d = tempfile::tempdir().unwrap();
    let (_, log) = orca_falso(d.path(), false);
    // Prepending a dir that holds only the double: the other tests here
    // name their `orca` by path and resolve `sh` further down `PATH`.
    let path = std::env::var("PATH").unwrap_or_default();
    std::env::set_var("PATH", format!("{}:{path}", d.path().display()));
    relay_harness::fabrica::cerrar_de_recibo(
        &serde_json::json!({"nombre": "otra", "handle": "term_prueba"}),
    )
    .unwrap();
    relay_harness::fabrica::cerrar_de_recibo(
        &serde_json::json!({"nombre": "orca", "handle": "term_prueba"}),
    )
    .unwrap();
    assert_eq!(
        lineas(&log),
        [
            "---",
            "terminal",
            "close",
            "--terminal",
            "term_prueba",
            "--json"
        ]
    );
}

/// A view tab opens once: a second call finds its title live.
#[test]
fn a_view_tab_is_opened_once() {
    let d = tempfile::tempdir().unwrap();
    let (bin, _) = orca_falso(d.path(), false);
    let orca = Orca::en(&bin.to_string_lossy());
    assert_eq!(asegurar_vista(&orca, d.path(), "PM a", "true"), Ok(true));
    assert_eq!(asegurar_vista(&orca, d.path(), "PM a", "true"), Ok(false));
}
