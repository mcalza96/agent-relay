//! T1D-BASES-SUELTAS: CLI callers resolve a gestion root to its inbox.
//!
//! End to end over the built binary: a gestion root never grows a
//! `<gestion>/.relay` stray; reads land under `<gestion>/inbox` and mail is
//! delivered to the inbox mailboxes.
#![allow(clippy::expect_used)]

use std::process::Command;

fn relay(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_relay"))
        .args(args)
        .output()
        .expect("relay runs")
}

#[test]
fn gestion_roots_resolve_to_the_inbox() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let gestion = tmp.path().join("gestion");
    let inbox = gestion.join("inbox");
    std::fs::create_dir_all(inbox.join(".lanzar")).expect("launch dir");

    // A read with a gestion root looks under <gestion>/inbox and never
    // creates <gestion>/.relay/eventos.db.
    let gestion_arg = gestion.to_string_lossy().into_owned();
    let shown = relay(&[
        "request",
        "show",
        "--id",
        "T1D-BASES--PM-test--00001",
        "--inbox",
        &gestion_arg,
    ]);
    assert!(
        !gestion.join(".relay").exists(),
        "the read grew a stray database beside the inbox"
    );
    assert!(
        !shown.status.success(),
        "an empty inbox has no such request"
    );

    // Mail sent to a gestion root lands in the inbox mailboxes, with the
    // outbox next to them instead of beside the inbox.
    let sent = relay(&[
        "inbox",
        "send",
        &gestion_arg,
        "--to",
        "PM-rust",
        "--from",
        "dev-test",
        "--msg",
        "[aviso] hola",
        "--ticket",
        "T1D",
    ]);
    assert!(
        sent.status.success(),
        "{}",
        String::from_utf8_lossy(&sent.stderr)
    );
    assert!(
        inbox.join("PM-rust.md").is_file(),
        "the message lands in <gestion>/inbox/PM-rust.md"
    );
    assert!(
        !gestion.join(".relay").exists(),
        "no outbox stray beside the inbox"
    );
}
