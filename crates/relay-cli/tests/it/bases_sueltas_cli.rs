//! T1D-BASES-SUELTAS: CLI callers resolve a gestion root to its inbox.
//!
//! End to end over the built binary: a gestion root never grows a
//! `<gestion>/.relay` stray; reads land under `<gestion>/inbox` and mail is
//! delivered to the inbox mailboxes.
#![allow(clippy::expect_used)]

fn relay(args: &[&str]) -> std::process::Output {
    relay_core::testkit::bin::relay!()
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

/// NR-CLI-RUTAS R2 (G-3579): a root that already is a gestion (it carries
/// `inbox/` or an `epic-*/STATUS.md` board) wins over a `AGENT_RELAY_GESTION`
/// exported in the environment. Before the fix `status` resolved through
/// `gestion_declarada` alone, so with `AGENT_RELAY_GESTION` pointing at another
/// gestion the command read that other gestion (in the gate, a real one
/// with a locked log) instead of the root it was given, and the suite
/// timed out instead of failing fast.
#[test]
fn gestion_root_with_board_wins_over_agent_relay_gestion() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let gestion = tmp.path().join("gestion");
    std::fs::create_dir_all(gestion.join("inbox")).expect("inbox");
    let epic = gestion.join("epic-x");
    std::fs::create_dir_all(&epic).expect("epic");
    std::fs::write(
        epic.join("STATUS.md"),
        "# STATUS\n\n| Ticket | Dev | PM | Estado |\n|---|---|---|---|\n| T-9 | dev-x | PM-x | estado-raro |\n",
    )
    .expect("board");
    let otra = tmp.path().join("otra");
    std::fs::create_dir_all(otra.join("inbox")).expect("otra inbox");

    let gestion_arg = gestion.to_string_lossy().into_owned();
    let shown = relay_core::testkit::bin::relay!()
        .env("AGENT_RELAY_GESTION", otra.as_os_str())
        .env_remove("GESTION")
        .args(["status", "revisar", &gestion_arg])
        .output()
        .expect("relay runs");
    let stdout = String::from_utf8_lossy(&shown.stdout);
    assert_eq!(shown.status.code(), Some(1), "stdout: {stdout}");
    assert!(
        stdout.contains("FLAG") && stdout.contains("estado-raro"),
        "the flagged row of the given root is reported, not the empty \"ok\" \
         of the AGENT_RELAY_GESTION gestion: {stdout}"
    );
}

/// A head opened before the check was retired still declares it in its own
/// `checks_registro`: the call must stay green or its PR cannot register.
#[test]
fn a_retired_registration_check_stays_green_for_open_heads() {
    let shown = relay(&[
        "status",
        "sin-retroceso",
        ".",
        "head",
        "inbox",
        "--main",
        "base",
        "--estado-ok",
        "",
    ]);
    assert_eq!(shown.status.code(), Some(0));
}
