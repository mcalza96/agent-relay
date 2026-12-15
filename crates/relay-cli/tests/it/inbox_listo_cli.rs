//! FLUJO-AVISOS-LANZADOR R4: a hand-sent `[listo]` is rejected in the Rust
//! core, for every transport. Only the delivery path (`dev_worktree`
//! entregar on accept) emits it. Regression for M-6732: a dev with the
//! binary kept sending `[listo]` and the PM got two notices.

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
fn manual_listo_is_rejected_and_delivery_path_still_emits() {
    let dir = tempfile::tempdir().map_err(|e| e.to_string());
    let Ok(dir) = dir else {
        panic!("tempdir");
    };
    // RUTA-NO-ES-BUZON: the entry chokepoint only accepts mailboxes, so the
    // fixture provisions the marker the writer would create on first send.
    std::fs::create_dir_all(dir.path().join(".relay")).expect("mailbox marker");
    let root = dir.path().to_string_lossy().to_string();

    // A dev hand-sending `[listo]` through the native binary is rejected:
    // no receipt, no second notice.
    let (code, _out, err) = relay(&[
        "inbox",
        "send",
        &root,
        "--to",
        "PM-x",
        "--from",
        "dev-T1",
        "[listo] T-1 reported: /tmp/report.md",
    ]);
    assert_ne!(code, 0, "a manual [listo] must fail");
    assert!(
        err.contains("devs never send it by hand"),
        "the rejection names the rule: {err}"
    );
    assert!(
        rows(dir.path(), "PM-x").is_empty(),
        "a rejected [listo] leaves no receipt"
    );

    // The delivery path still emits: same label, `dev_worktree` sender.
    let sha = "a".repeat(40);
    let notice = format!("[listo] T-1 {sha} gate verde");
    let (code, out, err) = relay(&[
        "inbox",
        "send",
        &root,
        "--to",
        "PM-x",
        "--from",
        "dev_worktree",
        &notice,
    ]);
    assert_eq!(code, 0, "the delivery path [listo] must land: {err}");
    assert!(
        out.trim_start().starts_with("M-"),
        "it prints the receipt: {out}"
    );
    assert_eq!(rows(dir.path(), "PM-x").len(), 1);

    // The M-6732 regression: after the real notice, another manual `[listo]`
    // is still rejected and the PM keeps a single notice, never two.
    let (code, _out, err) = relay(&[
        "inbox",
        "send",
        &root,
        "--to",
        "PM-x",
        "--from",
        "dev-T1",
        "[listo] T-1 reported: /tmp/report.md",
    ]);
    assert_ne!(code, 0, "a second manual [listo] must fail: {err}");
    assert_eq!(
        rows(dir.path(), "PM-x").len(),
        1,
        "no second notice lands next to the delivery one"
    );
}
