//! OBLIGACION-DEV-TERMINADO: answering a terminated dev (`--re M-N`)
//! closes the obligation without delivering; anything else behaves as before.
//!
//! End to end over the built binary (the native `send`, like
//! `encargo_obligacion.rs`).
#![allow(clippy::expect_used)]

use std::path::Path;
use std::process::{Command, Output};

const CUANDO: &str = "2026-12-08 15:04 +0000";

fn relay(inbox: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_relay"))
        .args(args)
        .env("RELAY_INBOX_CUANDO", CUANDO)
        .env("SCRUM_TEST_REPO", inbox)
        .env_remove("RELAY_INBOX")
        .output()
        .expect("relay runs")
}

fn send(inbox: &Path, from: &str, to: &str, text: &str, re: Option<&str>) -> Output {
    let root = inbox.to_string_lossy().into_owned();
    let mut args = vec![
        "inbox",
        "send",
        root.as_str(),
        "--to",
        to,
        "--from",
        from,
        text,
    ];
    if let Some(id) = re {
        args.extend(["--re", id]);
    }
    relay(inbox, &args)
}

fn id_of(out: &Output) -> String {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn abiertos(inbox: &Path) -> Vec<(String, String)> {
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    relay_log::encargos::abiertos(&base)
        .expect("rows")
        .into_iter()
        .map(|e| (e.para, e.id))
        .collect()
}

fn recibo_terminal(inbox: &Path, ticket: &str, estado: &str) {
    let dir = inbox.join(".lanzar");
    std::fs::create_dir_all(&dir).expect("lanzar");
    std::fs::write(
        dir.join(format!("P-{ticket}.delivery")),
        format!("{{\"ticket\": \"{ticket}\", \"status\": \"{estado}\"}}"),
    )
    .expect("receipt");
}

#[test]
fn re_to_a_terminated_dev_closes_without_delivering() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let id = id_of(&send(
        inbox,
        "dev-T1",
        "PM-x",
        "[bloqueo] falta un archivo",
        None,
    ));
    recibo_terminal(inbox, "T1", "descartado");

    let out = send(inbox, "PM-x", "dev-T1", "[respuesta] ya lo vi", Some(&id));
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("solicitante terminado"),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(abiertos(inbox).is_empty(), "the obligation stays open");
    assert!(
        !inbox.join("dev-T1.md").exists(),
        "a message reached a terminated dev"
    );
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let cierre: String = base
        .query_row(
            "SELECT cierre FROM encargos WHERE para = 'PM-x' AND id = ?1",
            [id.as_str()],
            |f| f.get(0),
        )
        .expect("cierre");
    assert!(
        cierre.contains("solicitante terminado"),
        "unexpected cierre: {cierre}"
    );
}

#[test]
fn re_to_a_dev_without_a_terminal_receipt_keeps_the_rejection() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let id = id_of(&send(
        inbox,
        "dev-T2",
        "PM-x",
        "[bloqueo] falta un archivo",
        None,
    ));

    let out = send(inbox, "PM-x", "dev-T2", "[respuesta] ya lo vi", Some(&id));
    assert!(!out.status.success(), "--re to a live dev path changed");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("dev terminado"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(abiertos(inbox).len(), 1, "the rejection closed the row");
    assert!(
        !inbox.join("dev-T2.md").exists(),
        "a rejected send wrote a message"
    );
}

#[test]
fn send_without_re_to_a_terminated_dev_keeps_the_rejection() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let _id = id_of(&send(
        inbox,
        "dev-T3",
        "PM-x",
        "[bloqueo] falta un archivo",
        None,
    ));
    recibo_terminal(inbox, "T3", "entregado");

    let out = send(inbox, "PM-x", "dev-T3", "[respuesta] ya lo vi", None);
    assert!(!out.status.success(), "send without --re was accepted");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("dev terminado"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(abiertos(inbox).len(), 1, "the rejection closed the row");
}
