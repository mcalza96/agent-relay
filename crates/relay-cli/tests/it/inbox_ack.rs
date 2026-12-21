//! ACK-POR-GENERACION: `relay inbox ack` tells the truth per id — one line
//! per id (`ok`, `ya leído`, `no existe`), one bad id never aborts the
//! rest, and any id that neither changed nor was already read exits
//! non-zero. An old generation acked and archived never swallows the ack
//! of the live row with the same id.
#![allow(clippy::expect_used)]

use std::path::Path;
use std::process::{Command, Output};

const CUANDO: &str = "2026-12-14 10:00 +0000";

fn relay(inbox: &Path, args: &[&str]) -> Output {
    // RUTA-NO-ES-BUZON: the entry chokepoint only accepts mailboxes, so the
    // fixture provisions the marker the writer would create on first send.
    std::fs::create_dir_all(inbox.join(".relay")).expect("mailbox marker");
    Command::new(env!("CARGO_BIN_EXE_relay"))
        .args(args)
        .env("RELAY_INBOX_CUANDO", CUANDO)
        .env("AGENT_RELAY_TEST_REPO", inbox)
        .env_remove("RELAY_INBOX")
        .output()
        .expect("relay runs")
}

fn send(inbox: &Path, from: &str, to: &str, text: &str) -> String {
    let root = inbox.to_string_lossy().into_owned();
    let out = relay(
        inbox,
        &[
            "inbox",
            "send",
            root.as_str(),
            "--to",
            to,
            "--from",
            from,
            text,
        ],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn ack(inbox: &Path, buzon: &str, ids: &[&str]) -> Output {
    let root = inbox.to_string_lossy().into_owned();
    let mut args = vec!["inbox", "ack", root.as_str(), buzon];
    args.extend(ids.iter().copied());
    relay(inbox, &args)
}

#[test]
fn ack_of_three_ids_marks_the_third_prints_all_three_and_fails() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let primero = send(inbox, "dev-A", "PM-x", "[aviso] uno");
    let _segundo = send(inbox, "dev-B", "PM-x", "[aviso] dos");
    // M-1 already read: the second ack of the same id changes nothing.
    let ya = ack(inbox, "PM-x", &[primero.as_str()]);
    assert!(
        ya.status.success(),
        "{}",
        String::from_utf8_lossy(&ya.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&ya.stdout).trim(),
        format!("{primero}: ok")
    );

    let tres = ack(inbox, "PM-x", &[primero.as_str(), "M-404", "M-2"]);
    assert!(
        !tres.status.success(),
        "an unknown id must exit non-zero: {}",
        String::from_utf8_lossy(&tres.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&tres.stdout).trim(),
        format!("{primero}: ya leído\nM-404: no existe\nM-2: ok")
    );
    // The third id changed despite the bad one in the middle.
    let filas = relay_notify::mailbox::Mailbox::new(inbox, "PM-x")
        .and_then(|m| m.messages())
        .expect("mailbox");
    assert!(filas.iter().all(|m| !m.unread()), "{filas:?}");
}

#[test]
fn ack_marks_the_live_row_despite_an_acked_archived_generation() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    // Legacy shape of portafolio buzon:PO M-187..M-196: the 2026-11-03
    // generation is acked and archived, the 2026-11-04 one is live.
    std::fs::write(
        inbox.join("PO.md"),
        "# Inbox of PO\n\n| Id | From | Sent | Message | Read |\n|---|---|---|---|---|\n\
         | M-1 | PM-nucleo | 2026-11-04 10:16 -0300 | [encargo] nuevo | unread |\n",
    )
    .expect("live fixture");
    std::fs::create_dir(inbox.join("archivo")).expect("archivo");
    std::fs::write(
        inbox.join("archivo").join("PO-2026-11.md"),
        "| M-1 | Director-entrega | 2026-11-03 15:19 -0300 | [decisión] vieja | 2026-11-03 16:00 -0300 |\n",
    )
    .expect("archived fixture");

    let out = ack(inbox, "PO", &["M-1"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "M-1: ok");
    let vista = std::fs::read_to_string(inbox.join("PO.md")).expect("view");
    assert!(vista.contains("| M-1 | PM-nucleo | 2026-11-04 10:16 -0300 | [encargo] nuevo | 2026-12-14 10:00 +0000 |"), "{vista}");
}
