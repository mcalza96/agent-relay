//! MANDATO-OPENCODE: `relay mandate nudge` answers an idle session. With no
//! live mandate (or nothing in reach) it says null and writes no mail, so an
//! idle PM without orders is never woken.

use std::path::PathBuf;
use std::process::Command;

fn inbox() -> PathBuf {
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("nudge-{}-{n}", std::process::id()));
    let inbox = dir.join("inbox");
    std::fs::create_dir_all(&inbox).unwrap();
    inbox
}

fn nudge(inbox: &PathBuf, to: &str) -> serde_json::Value {
    let out = Command::new(env!("CARGO_BIN_EXE_relay"))
        .args(["mandate", "nudge", "--inbox"])
        .arg(inbox)
        .args(["--to", to, "--send"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn without_a_mandate_nothing_is_sent() {
    let inbox = inbox();
    assert_eq!(nudge(&inbox, "PM-x")["nudge"], serde_json::Value::Null);
    assert!(!inbox.join("PM-x.md").exists());
}

#[test]
fn a_mandate_with_nothing_in_reach_does_not_wake() {
    let inbox = inbox();
    let abierto = Command::new(env!("CARGO_BIN_EXE_relay"))
        .args(["mandate", "open", "--inbox"])
        .arg(&inbox)
        .args([
            "--by",
            "owner",
            "--to",
            "PM-x",
            "--words",
            "keep going",
            "--ticket",
            "T-NONE",
        ])
        .output()
        .unwrap();
    assert!(
        abierto.status.success(),
        "{}",
        String::from_utf8_lossy(&abierto.stderr)
    );
    assert_eq!(nudge(&inbox, "PM-x")["nudge"], serde_json::Value::Null);
    assert!(!inbox.join("PM-x.md").exists());
}
