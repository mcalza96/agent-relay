//! RUST-93B2-HUBS-OPS B1: `relay inbox avisar` is the production door over
//! `relay_avisos::envio::enviar` (routing + dedup + replacement + wake).
//! The live case is an explicit recipient with a fact key: the second send
//! reuses the row instead of writing a twin.

use std::path::PathBuf;
use std::process::Command;

fn relay(args: &[&str]) -> (i32, String, String) {
    let mut cmd = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_relay")));
    cmd.args(args);
    // The native send wakes the addressee; the suite never launches anything.
    cmd.env("SCRUM_TEST_REPO", "1");
    match cmd.output() {
        Ok(o) => (
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&o.stdout).to_string(),
            String::from_utf8_lossy(&o.stderr).to_string(),
        ),
        Err(e) => (-1, String::new(), e.to_string()),
    }
}

fn rows(root: &std::path::Path, pm: &str) -> Vec<String> {
    let text = std::fs::read_to_string(root.join(format!("{pm}.md"))).unwrap_or_default();
    text.lines()
        .filter(|l| l.trim_start().starts_with("| M-"))
        .map(str::to_string)
        .collect()
}

#[test]
fn avisar_sends_once_and_reuses_the_row_for_the_same_fact() {
    let dir = tempfile::tempdir().unwrap();
    // RUTA-NO-ES-BUZON: the entry chokepoint only accepts mailboxes, so the
    // fixture provisions the marker the writer would create on first send.
    std::fs::create_dir_all(dir.path().join(".relay")).unwrap();
    let root = dir.path().to_string_lossy().to_string();
    let base = [
        "inbox",
        "avisar",
        &root,
        "--clase",
        "tecnico",
        "--remitente",
        "gate-cola",
        "--texto",
        "[aviso] gate G-1 running",
        "--pm",
        "PM-x",
        "--objeto",
        "T--PM-x--1",
        "--head",
        "abc123",
    ];
    let (code, out, err) = relay(&base);
    assert_eq!(code, 0, "first avisar must succeed: {err}");
    let mid = out.trim().to_string();
    assert!(!mid.is_empty(), "the door prints the row id");
    assert_eq!(rows(dir.path(), "PM-x").len(), 1);

    // Same fact key: dedup reuses the row, no twin.
    let (code2, out2, err2) = relay(&base);
    assert_eq!(code2, 0, "repeated avisar must succeed: {err2}");
    assert_eq!(out2.trim(), mid, "dedup returns the same row id");
    assert_eq!(rows(dir.path(), "PM-x").len(), 1, "no duplicate row");

    // Misuse (no --texto) exits 2.
    let (bad, _, _) = relay(&[
        "inbox",
        "avisar",
        &root,
        "--clase",
        "tecnico",
        "--remitente",
        "gate-cola",
    ]);
    assert_eq!(bad, 2);
}
