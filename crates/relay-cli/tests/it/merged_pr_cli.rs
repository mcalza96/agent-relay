//! RUST-63: `relay motor --payload-json` serves the merged-PR op.
//!
//! On main the op does not exist and the bridge exits 1 with an unknown-op
//! error; with the change it exits 0. No `unwrap`/`expect`: failures are
//! asserted, not raised.

use std::path::PathBuf;
use std::process::Command;

fn binary() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_relay"))
}

fn engine(payload: &str) -> (i32, String) {
    let output = Command::new(binary())
        .args(["motor", "--payload-json", payload])
        .output()
        .map_err(|e| format!("the relay binary runs ({e})"));
    match output {
        Ok(output) => (
            output.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&output.stdout).to_string(),
        ),
        Err(detail) => (-1, detail),
    }
}

#[test]
fn watch_merged_with_nothing_watched_answers_from_the_binary() {
    let payload = serde_json::json!({
        "op": "pr.watch_merged",
        "repo": "/missing",
        "watched": [],
    })
    .to_string();
    let (code, text) = engine(&payload);
    assert_eq!(code, 0, "motor pr.watch_merged exits 0: {text}");
    let answer: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    assert_eq!(answer.get("queries"), Some(&serde_json::Value::from(0)));
}
