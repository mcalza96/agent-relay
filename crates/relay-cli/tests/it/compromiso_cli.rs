//! COMPROMISO-C2: `relay compromiso mios` lists the holder's open
//! commitments, a mandate opening ensures one per in-scope ticket with
//! `raiz = MD-N`, and the deleted planner verbs answer usage errors.

#![allow(clippy::unwrap_used, clippy::expect_used)]
use std::path::{Path, PathBuf};

fn temporal(nombre: &str) -> PathBuf {
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("{nombre}-{}-{n}", std::process::id()));
    std::fs::create_dir_all(dir.join("inbox")).expect("inbox");
    // RUTA-NO-ES-BUZON: the entry chokepoint only accepts mailboxes, so the
    // fixture provisions the marker the writer would create on first send.
    std::fs::create_dir_all(dir.join("inbox").join(".relay")).expect("marker");
    dir.join("inbox")
}

fn relay(args: &[&str]) -> std::process::Output {
    relay_core::testkit::bin::relay!()
        .args(args)
        .env_remove("RELAY_INBOX")
        .output()
        .expect("relay runs")
}

fn open_mandate(inbox: &Path) -> String {
    let out = relay(&[
        "mandate",
        "open",
        "--inbox",
        &inbox.to_string_lossy(),
        "--by",
        "owner",
        "--to",
        "PM-x",
        "--words",
        "keep going",
        "--ticket",
        "T-1",
        "--ticket",
        "T-2",
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&out.stdout).expect("mandate json");
    value["id"].as_str().expect("MD-N").to_string()
}

#[test]
fn a_mandate_open_ensures_one_commitment_per_ticket_with_its_root() {
    let inbox = temporal("compromiso-mandato");
    let md = open_mandate(&inbox);
    assert_eq!(md, "MD-1");

    let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).expect("db");
    let rows = relay_log::compromiso::abiertas_de(&base, "PM-x").expect("rows");
    let mut got: Vec<(Option<String>, Option<String>)> = rows
        .iter()
        .map(|e| (e.objeto.clone(), e.raiz.clone()))
        .collect();
    got.sort();
    assert_eq!(
        got,
        vec![
            (Some("ticket:T-1".to_string()), Some("MD-1".to_string())),
            (Some("ticket:T-2".to_string()), Some("MD-1".to_string())),
        ]
    );
}

#[test]
fn compromiso_mios_lists_holder_object_action_and_quiet_since() {
    let inbox = temporal("compromiso-mios");
    open_mandate(&inbox);

    let out = relay(&[
        "compromiso",
        "mios",
        &inbox.to_string_lossy(),
        "--buzon",
        "PM-x",
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2, "{text}");
    for (line, ticket) in lines.iter().zip(["T-1", "T-2"]) {
        assert!(line.contains("PM-x"), "{line}");
        assert!(line.contains(&format!("ticket:{ticket}")), "{line}");
        assert!(line.contains("quiet-since"), "{line}");
        assert!(
            line.contains(&format!("el ticket {ticket} sigue sin integrarse")),
            "{line}"
        );
    }

    // Another mailbox owes nothing: an empty answer, exit 0.
    let out = relay(&[
        "compromiso",
        "mios",
        &inbox.to_string_lossy(),
        "--buzon",
        "PM-nadie",
    ]);
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).trim().is_empty());
}

#[test]
fn mandate_nudge_and_next_no_longer_exist() {
    let inbox = temporal("compromiso-sin-planner");
    for verb in ["nudge", "next"] {
        let out = relay(&[
            "mandate",
            verb,
            "--inbox",
            &inbox.to_string_lossy(),
            "--to",
            "PM-x",
        ]);
        assert_eq!(out.status.code(), Some(2), "{verb}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("usage: relay mandate"),
            "{verb}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}
