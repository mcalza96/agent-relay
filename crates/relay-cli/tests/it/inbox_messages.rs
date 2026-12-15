//! RUST-93B2-HUBS-OPS B4: `relay inbox messages` and `relay inbox
//! mailboxes` read mailboxes as JSON, and `relay inbox reemplazar` marks the
//! previous skill row read. The live case is the skill sync, which stops
//! parsing mailbox files and dates in Python.

use std::path::PathBuf;
use std::process::Command;

fn relay(args: &[&str]) -> (i32, String, String) {
    let mut cmd = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_relay")));
    cmd.args(args);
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

#[test]
fn messages_mailboxes_and_reemplazar_serve_the_skill_sync() {
    let dir = tempfile::tempdir().unwrap();
    // RUTA-NO-ES-BUZON: the entry chokepoint only accepts mailboxes, so the
    // fixture provisions the marker the writer would create on first send.
    std::fs::create_dir_all(dir.path().join(".relay")).unwrap();
    let root = dir.path().to_string_lossy().to_string();

    let (code, _, err) = relay(&[
        "inbox",
        "send",
        &root,
        "--from",
        "skill",
        "--to",
        "PM-x",
        "[aviso] hello skill",
    ]);
    assert_eq!(code, 0, "send must succeed: {err}");

    let (code, out, err) = relay(&["inbox", "messages", &root, "PM-x"]);
    assert_eq!(code, 0, "messages must succeed: {err}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    let msgs = v["messages"].as_array().unwrap();
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0]["text"], "[aviso] hello skill");
    assert_eq!(msgs[0]["unread"], true);
    assert!(
        msgs[0]["epoch"].is_number(),
        "epoch carries the FMT date in seconds: {out:?}"
    );
    let mid = msgs[0]["id"].as_str().unwrap().to_string();

    let (code, out, err) = relay(&["inbox", "mailboxes", &root]);
    assert_eq!(code, 0, "mailboxes must succeed: {err}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert!(
        v["mailboxes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m == "PM-x"),
        "PM-x is listed: {out:?}"
    );

    // Reemplazar marks the previous row read, noting its replacement.
    let (code, out, err) = relay(&[
        "inbox",
        "reemplazar",
        &root,
        "--buzon",
        "PM-x",
        "--mid",
        &mid,
        "--por",
        "M-2",
    ]);
    assert_eq!(code, 0, "reemplazar must succeed: {err}");
    assert_eq!(out.trim(), "ok");

    let (code, out, err) = relay(&["inbox", "messages", &root, "PM-x"]);
    assert_eq!(code, 0, "messages must succeed: {err}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    let msgs = v["messages"].as_array().unwrap();
    assert_eq!(msgs[0]["unread"], false);
    assert!(
        msgs[0]["text"].as_str().unwrap().contains("M-2"),
        "the row notes its replacement: {:?}",
        msgs[0]["text"]
    );
}
