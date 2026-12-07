//! PANEL-SIN-CREAR-BASE: `relay request show` with `ids` reads receipts
//! without creating the event DB of a management dir that has none.

use std::process::Command;

#[test]
fn reading_receipts_in_a_batch_never_creates_the_event_db() {
    let tmp = tempfile::tempdir().unwrap();
    let inbox = tmp.path().join("inbox");
    std::fs::create_dir_all(inbox.join(".lanzar")).unwrap();
    std::fs::write(
        inbox.join(".lanzar").join("T--PM-x--1.delivery"),
        r#"{"id":"T--PM-x--1","status":"delivered"}"#,
    )
    .unwrap();
    let payload = serde_json::json!({"ids": ["T--PM-x--1", "U--PM-x--2"], "inbox": inbox});
    let out = Command::new(env!("CARGO_BIN_EXE_relay"))
        .args(["request", "show", "--payload-json", &payload.to_string()])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["recibos"]["T--PM-x--1"]["status"], "delivered");
    assert!(v["recibos"]["U--PM-x--2"].is_null());
    assert!(
        !relay_log::ruta_db(&inbox).exists(),
        "the read created the event DB"
    );
}
