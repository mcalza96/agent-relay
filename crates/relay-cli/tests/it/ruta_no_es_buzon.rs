//! RUTA-NO-ES-BUZON: `relay <cmd> --help` and `relay <cmd> G-1` answer the
//! exact usage (exit 2) and create nothing in the cwd. The positional
//! `<inbox>` never reaches a writer unchecked: every case below runs the
//! real binary with its cwd on a scratch dir and fails when the dir gains
//! any entry.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::process::Command;

fn run_in_empty_cwd(args: &[&str]) -> (i32, String) {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let cwd = tmp.path().join("cwd");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&cwd).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_relay"))
        .env("HOME", &home)
        .env("AGENT_RELAY_DIR", home.join(".agent-relay"))
        .current_dir(&cwd)
        .args(args)
        .output()
        .expect("relay runs");
    let code = out.status.code().unwrap_or(-1);
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    let leftovers: Vec<String> = std::fs::read_dir(&cwd)
        .expect("read cwd")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        leftovers.is_empty(),
        "{args:?} created {leftovers:?} in the cwd"
    );
    (code, stderr)
}

fn refuses_without_touching(args: &[&str]) {
    let (code, stderr) = run_in_empty_cwd(args);
    assert_eq!(code, 2, "{args:?}: {stderr}");
    assert!(
        stderr.contains("usage:") || stderr.contains("uso:"),
        "{args:?} must print the exact usage: {stderr}"
    );
}

#[test]
fn flag_or_id_as_inbox_exits_2_and_creates_nothing() {
    for args in [
        &["despertar", "G-1", "PM-x"][..],
        &["despertar", "--help", "PM-x"][..],
        &["wake", "G-1", "PM-x"][..],
        &["wake", "--help", "PM-x"][..],
        &["wake", "--pm", "G-1", "PM-x"][..],
        &["compromiso", "mios", "G-1", "--buzon", "PM-x"][..],
        &[
            "inbox", "send", "G-1", "--from", "a", "--to", "b", "--msg", "hola",
        ][..],
        &[
            "inbox", "send", "--help", "--from", "a", "--to", "b", "--msg", "hola",
        ][..],
        &[
            "inbox",
            "avisar",
            "G-1",
            "--clase",
            "c",
            "--remitente",
            "r",
            "--texto",
            "t",
        ][..],
        &[
            "inbox", "lanzar", "G-1", "--pm", "PM-x", "--ticket", "T-1", "--prompt", "p", "--repo",
            "r",
        ][..],
        &["costo_fondo", "resumen", "G-1"][..],
        &["costo_fondo", "resumen", "--help"][..],
        &["alarma", "infra-interrumpida", "G-1", "--id", "x"][..],
        &["alarma", "infra-interrumpida", "--help", "--id", "x"][..],
        &["db", "pedido", "G-1", "--inbox", "G-1"][..],
        &["mandate", "show", "--inbox", "G-1"][..],
        &["log", "import", "--inbox", "G-1"][..],
        &["avisos", "pasar", "--inbox", "G-1"][..],
        &[
            "mapa-compactacion",
            "G-1",
            "--sesion",
            "s",
            "--worktree",
            "w",
        ][..],
        &["skill_al_dia", "G-1"][..],
        &["lanzar", "G-1"][..],
        &["lanzar", "--help"][..],
        &[
            "lanzar", "vigia", "G-1", "--sid", "s", "--pid", "1", "--salida", "f",
        ][..],
        &["sesiones", "show", "G-1"][..],
        &["sesiones", "show", "--help"][..],
        &["sesiones", "migrate", "G-1"][..],
    ] {
        refuses_without_touching(args);
    }
}
