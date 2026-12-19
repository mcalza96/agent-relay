//! `--to PO` without a declaration stays the historic `PO`.
//!
//! The declared case (`--to PO` lands in the mailbox the management declares,
//! whatever its value) is locked in `buzon_unico`. Regression for 2026-12-09:
//! PO-costos wrote to `PO` in agent-relay, whose PO is `claude`, and its
//! blocks sat in a `PO.md` nobody reads.

use std::path::{Path, PathBuf};
use std::process::Command;

fn relay(args: &[&str]) -> (i32, String) {
    let mut cmd = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_relay")));
    cmd.args(args);
    // The native send wakes the addressee; the suite never launches anything.
    cmd.env("SCRUM_TEST_REPO", "1");
    match cmd.output() {
        Ok(o) => (
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&o.stderr).to_string(),
        ),
        Err(e) => (-1, e.to_string()),
    }
}

fn rows(inbox: &Path, mailbox: &str) -> usize {
    std::fs::read_to_string(inbox.join(format!("{mailbox}.md")))
        .unwrap_or_default()
        .lines()
        .filter(|l| l.trim_start().starts_with("| M-"))
        .count()
}

/// Inbox under its own (empty) config, so the walk-up never reaches an
/// outer checkout, plus the mailbox marker the writer would create.
fn gestion() -> (tempfile::TempDir, PathBuf) {
    let Ok(dir) = tempfile::tempdir() else {
        panic!("tempdir");
    };
    std::fs::create_dir_all(dir.path().join(".git")).unwrap_or_default();
    std::fs::create_dir_all(dir.path().join(".agent-relay")).unwrap_or_default();
    std::fs::write(dir.path().join(".agent-relay/proyecto.toml"), "").unwrap_or_default();
    let inbox = dir.path().join("inbox");
    std::fs::create_dir_all(&inbox).unwrap_or_default();
    // RUTA-NO-ES-BUZON: the entry chokepoint only accepts mailboxes, so the
    // fixture provisions the marker the writer would create on first send.
    std::fs::create_dir_all(inbox.join(".relay")).unwrap_or_default();
    (dir, inbox)
}

fn send_to_po(inbox: &Path) -> (i32, String) {
    let root = inbox.to_string_lossy().to_string();
    relay(&[
        "inbox",
        "send",
        &root,
        "--to",
        "PO",
        "--from",
        "PO-costos",
        "[aviso] hola",
    ])
}

#[test]
fn to_po_without_a_declaration_stays_po() {
    let (_dir, inbox) = gestion();
    let (code, err) = send_to_po(&inbox);
    assert_eq!(code, 0, "{err}");
    assert_eq!(rows(&inbox, "PO"), 1);
}
