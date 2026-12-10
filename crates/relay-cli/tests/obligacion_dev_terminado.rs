//! OBLIGACION-DEV-TERMINADO (R3): `--re` to a terminated dev closes the
//! obligation without delivering; to a live dev it delivers like before.
//!
//! End to end over the built binary. The opencode store is seeded here,
//! outside `src/`, so `relay-cli` keeps a single writer (`relay-log`) for
//! the event store (`single_writer`).
#![allow(clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const CUANDO: &str = "2026-12-08 15:04 +0000";

fn relay(inbox: &Path, db: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_relay"))
        .args(args)
        .env("RELAY_INBOX_CUANDO", CUANDO)
        .env("SCRUM_TEST_REPO", inbox)
        .env("OPENCODE_DB", db)
        .env_remove("RELAY_INBOX")
        .output()
        .expect("relay runs")
}

fn send(inbox: &Path, db: &Path, from: &str, to: &str, text: &str, re: Option<&str>) -> Output {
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
    relay(inbox, db, &args)
}

fn id_of(out: &Output) -> String {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// Temp opencode store with `ses-viva-cli` busy. The title avoids `dev ` so
/// no live-process check orphans the session.
fn busy_store() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let db = tmp.path().join("opencode.db");
    let base = rusqlite::Connection::open(&db).expect("opencode db");
    base.execute_batch(
        "CREATE TABLE session_v2 (id TEXT PRIMARY KEY, time_archived INTEGER, \
         time_busy INTEGER, time_idle INTEGER, title TEXT)",
    )
    .expect("schema");
    base.execute(
        "INSERT INTO session_v2 (id, time_archived, time_busy, time_idle, title) \
         VALUES ('ses-viva-cli', NULL, 200, 100, 'PM-x')",
        [],
    )
    .expect("row");
    (tmp, db)
}

fn lanzamiento(inbox: &Path, id: &str, sesion: &str, estado: &str, ticket: &str) {
    use std::io::Write;
    let dir = inbox.join(".lanzar");
    std::fs::create_dir_all(&dir).expect("lanzar");
    let mut log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("log"))
        .expect("log");
    writeln!(
        log,
        r#"{{"id": "{id}", "session": "{sesion}", "status": "{estado}", "ticket": "{ticket}"}}"#,
    )
    .expect("line");
}

fn abierta(inbox: &Path, id: &str) -> bool {
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    relay_log::encargos::abierto(&base, "PM-x", id).expect("row")
}

fn mensajes(inbox: &Path, buzon: &str) -> usize {
    relay_notify::mailbox::Mailbox::new(inbox, buzon)
        .and_then(|m| m.messages())
        .expect("mailbox")
        .len()
}

#[test]
fn re_to_a_terminated_dev_closes_without_delivering() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    // No launch record behind dev-T1 and no store to read: nothing can answer.
    let missing = inbox.join("no-opencode.db");

    let id = id_of(&send(
        inbox,
        &missing,
        "dev-T1",
        "PM-x",
        "[encargo] revisa el diff",
        None,
    ));
    assert!(abierta(inbox, &id), "the encargo opens an obligation");

    let out = send(
        inbox,
        &missing,
        "PM-x",
        "dev-T1",
        "[respuesta] listo",
        Some(&id),
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("solicitante terminado"), "{stdout}");
    assert!(!abierta(inbox, &id), "the obligation stays open");
    assert_eq!(mensajes(inbox, "PM-x"), 1, "only the encargo was delivered");
    assert!(
        !inbox.join("dev-T1.md").exists(),
        "a message reached a terminated dev"
    );
}

#[test]
fn re_to_a_live_dev_delivers_like_before() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let (_store, db) = busy_store();
    lanzamiento(inbox, "P9", "ses-viva-cli", "lanzado", "VIVO");

    let id = id_of(&send(
        inbox,
        &db,
        "dev-VIVO",
        "PM-x",
        "[encargo] revisa el diff",
        None,
    ));
    assert!(abierta(inbox, &id), "the encargo opens an obligation");

    // A `[respuesta]` label would hit the ENCARGO-OBJETO rule (a ticket
    // object closes on its launch/delivery event, never on a reply), so the
    // live reply below uses another allowed label: it takes the normal
    // deliver+close path.
    let out = send(
        inbox,
        &db,
        "PM-x",
        "dev-VIVO",
        "[reporte] avance listo",
        Some(&id),
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        !stdout.contains("solicitante terminado"),
        "a live dev keeps the normal reply path: {stdout}"
    );
    assert_eq!(
        mensajes(inbox, "dev-VIVO"),
        1,
        "the reply reaches the live dev"
    );
    assert!(!abierta(inbox, &id), "the answered obligation closes");
}
