//! `relay control` (PY-CUT-OPENCODE): the auditor's read-only check,
//! ported from `adapters/opencode/control.sh`.
//!
//! The fixture builds a repo (one commit), a gestion inbox (a PO mailbox,
//! a `.lanzar` queue file, a `.wakes.log` tail) and a minimal opencode
//! store (an active session with a forbidden command and a PO turn). The
//! report must name every section and the fixture rows; misuse exits 2.

use std::path::{Path, PathBuf};
use std::process::Command;

use rusqlite::Connection;

fn relay(args: &[&str], envs: &[(&str, &str)]) -> (i32, String, String) {
    let mut cmd = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_relay")));
    cmd.args(args);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    match cmd.output() {
        Ok(o) => (
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&o.stdout).to_string(),
            String::from_utf8_lossy(&o.stderr).to_string(),
        ),
        Err(e) => (-1, String::new(), e.to_string()),
    }
}

fn git(repo: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    assert!(ok, "git {args:?} failed");
}

/// A repo with one commit and a gestion inbox carrying PO mail.
fn repo_con_buzon() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    git(d.path(), &["init", "-q", "-b", "main"]);
    git(d.path(), &["config", "user.email", "t@t"]);
    git(d.path(), &["config", "user.name", "t"]);
    std::fs::write(d.path().join("a.txt"), "uno\n").unwrap();
    git(d.path(), &["add", "."]);
    git(d.path(), &["commit", "-qm", "semilla"]);
    let inbox = d.path().join("inbox");
    std::fs::create_dir_all(inbox.join(".lanzar")).unwrap();
    std::fs::write(inbox.join(".lanzar").join("M-1.json"), "{}\n").unwrap();
    std::fs::write(
        inbox.join("PO.md"),
        "# Inbox of PO\n\n| Id | From | Sent | Message | Read |\n|---|---|---|---|---|\n\
         | M-1 | PM-a | 2026-01-01 00:00 +0000 | hola | unread |\n\
         | M-2 | PM-a | 2026-01-01 00:01 +0000 | adios | read |\n",
    )
    .unwrap();
    std::fs::write(
        inbox.join(".wakes.log"),
        "2026-01-01 00:00 PO woke ses_a for M-1\n2026-01-01 00:01 PM-a held nada\n",
    )
    .unwrap();
    d
}

/// Minimal opencode store: one active session with a forbidden command,
// one PO turn, and one dev pair for the duplicate scan.
fn tienda() -> (tempfile::TempDir, PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let ruta = d.path().join("opencode.db");
    let db = Connection::open(&ruta).unwrap();
    db.execute_batch(
        "create table session_v2 (id, parent_id, title, directory, time_archived, time_busy, time_idle); \
         create table session_message (id integer primary key, session_id, type, time_created, time_updated, data);",
    )
    .unwrap();
    let ahora_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|t| t.as_millis() as i64)
        .unwrap_or(0);
    let hace_ms = ahora_ms - 60_000;
    db.execute(
        "insert into session_v2 values ('ses_a', null, 'PM-a sesion', '/r', null, ?1, ?2)",
        [hace_ms, hace_ms - 1_000],
    )
    .unwrap();
    db.execute(
        "insert into session_v2 values ('ses_po', null, 'PO principal', '/r', null, 0, ?1)",
        [hace_ms],
    )
    .unwrap();
    let user = r#"{"content": [{"text": "hola"}]}"#;
    db.execute(
        "insert into session_message (session_id, type, time_created, time_updated, data) \
         values ('ses_a', 'user', ?1, ?1, ?2)",
        rusqlite::params![hace_ms, user],
    )
    .unwrap();
    let tool =
        r#"{"content": [{"type": "tool", "state": {"input": {"command": "git stash push"}}}]}"#;
    db.execute(
        "insert into session_message (session_id, type, time_created, time_updated, data) \
         values ('ses_a', 'assistant', ?1, ?1, ?2)",
        rusqlite::params![hace_ms, tool],
    )
    .unwrap();
    db.execute(
        "insert into session_message (session_id, type, time_created, time_updated, data) \
         values ('ses_po', 'user', ?1, ?1, ?2)",
        rusqlite::params![hace_ms, user],
    )
    .unwrap();
    (d, ruta)
}

#[test]
fn report_names_every_section_and_the_fixture_rows() {
    let repo = repo_con_buzon();
    let (_tienda, db) = tienda();
    let root = repo.path().to_string_lossy().into_owned();
    let (code, out, err) = relay(
        &["control", &root, "60"],
        &[("OPENCODE_DB", &db.to_string_lossy())],
    );
    assert_eq!(code, 0, "the auditor reports: {err}");
    for seccion in [
        "== ",
        "· últimos 60 min ==",
        "-- commits",
        "-- sesiones activas (título | mensajes | último)",
        "-- devs duplicados (mismo ticket, varias sesiones activas)",
        "-- comandos prohibidos o sospechosos",
        "-- pedidos en ",
        "-- buzón PO: 2 filas y 1 sin leer",
        "-- D-282: turnos del PO en la ventana, despertares y retenciones",
        "-- mensajes al PO sin tipo (deberían bajar)",
    ] {
        assert!(out.contains(seccion), "missing {seccion:?}: {out:?}");
    }
    assert!(out.contains("semilla"), "the repo commit shows: {out:?}");
    assert!(
        out.contains("PM-a sesion"),
        "the active session shows: {out:?}"
    );
    assert!(
        out.lines()
            .any(|l| l.contains("PM-a sesion") && l.contains('2')),
        "the active session shows its message count: {out:?}"
    );
    assert!(
        out.contains("git stash push"),
        "the forbidden command shows: {out:?}"
    );
    assert!(out.contains("M-1.json"), "the queue file shows: {out:?}");
    assert!(
        out.contains("PO woke ses_a"),
        "the wake tail shows: {out:?}"
    );
}

#[test]
fn missing_store_reads_as_empty() {
    let repo = repo_con_buzon();
    let root = repo.path().to_string_lossy().into_owned();
    let ghost = Path::new("/nonexistent-control-opencode.db");
    let (code, out, err) = relay(
        &["control", &root, "60"],
        &[("OPENCODE_DB", &ghost.to_string_lossy())],
    );
    assert_eq!(code, 0, "a missing store still reports: {err}");
    assert!(
        out.contains("-- sesiones activas (título | mensajes | último)"),
        "sections still print: {out:?}"
    );
    assert!(
        !out.contains("PM-a sesion"),
        "no store rows leak in: {out:?}"
    );
}

#[test]
fn misuse_exits_two() {
    let (code, _, _) = relay(&["control"], &[]);
    assert_eq!(code, 2, "a missing repo is misuse");
    let repo = repo_con_buzon();
    let root = repo.path().to_string_lossy().into_owned();
    let (code, _, _) = relay(&["control", &root, "cero"], &[]);
    assert_eq!(code, 2, "a bad window is misuse");
    let (code, _, _) = relay(&["control", "/nonexistent-control-repo", "10"], &[]);
    assert_eq!(code, 1, "a missing repo fails");
}
