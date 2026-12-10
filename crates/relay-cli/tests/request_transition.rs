//! RUST-93B2-HUBS-OPS B2: `relay request transition` rejects terminal
//! receipts, regressions and foreign ids. `closed` never reopens,
//! `delivered` never regresses, and a foreign id creates no ghost claim.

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

fn transition(
    inbox: &std::path::Path,
    id: &str,
    datos: &serde_json::Value,
) -> (i32, String, String) {
    let payload = serde_json::json!({"id": id, "datos": datos, "inbox": inbox, "origen": "test"});
    relay(&[
        "request",
        "transition",
        "--payload-json",
        &payload.to_string(),
    ])
}

fn setup() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join(".lanzar")).unwrap();
    dir
}

fn write_receipt(dir: &tempfile::TempDir, id: &str, status: &str) {
    std::fs::write(
        dir.path().join(".lanzar").join(format!("{id}.delivery")),
        serde_json::json!({"id": id, "status": status}).to_string(),
    )
    .unwrap();
}

fn ghosts(dir: &tempfile::TempDir) -> Vec<String> {
    std::fs::read_dir(dir.path().join(".lanzar"))
        .map(|it| {
            it.filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().to_string())
                .filter(|n| n.ends_with(".claim"))
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn transition_rejects_terminals_regressions_and_foreign_ids() {
    let dir = setup();

    // A closed receipt never reopens.
    write_receipt(&dir, "T--PM-x--1", "closed");
    let (code, _, _) = transition(
        dir.path(),
        "T--PM-x--1",
        &serde_json::json!({"id": "T--PM-x--1", "status": "en_gate"}),
    );
    assert_ne!(code, 0, "closed must not reopen");

    // A delivered receipt never regresses to a working state.
    write_receipt(&dir, "T--PM-x--2", "delivered");
    let (code, _, _) = transition(
        dir.path(),
        "T--PM-x--2",
        &serde_json::json!({"id": "T--PM-x--2", "status": "en_gate"}),
    );
    assert_ne!(code, 0, "delivered must not regress");

    // A foreign id creates no ghost claim.
    let (code, _, _) = transition(
        dir.path(),
        "T--PM-x--50",
        &serde_json::json!({"id": "T--PM-x--50", "status": "lanzado"}),
    );
    assert_ne!(code, 0, "a foreign id must be rejected");
    assert!(
        ghosts(&dir).is_empty(),
        "no ghost claim may be created: {:?}",
        ghosts(&dir)
    );

    // A live receipt still moves forward through the typed door.
    write_receipt(&dir, "T--PM-x--3", "lanzado");
    let payload = serde_json::json!({
        "id": "T--PM-x--3",
        "inbox": dir.path(),
        "origen": "test",
        "a": "en_gate",
        "datos": {"motivo": "x"},
    });
    let (code, out, err) = relay(&[
        "request",
        "transition",
        "--payload-json",
        &payload.to_string(),
    ]);
    assert_eq!(code, 0, "a live receipt must update: {err}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["status"], "en_gate");
    assert_eq!(v["motivo"], "x");
}
