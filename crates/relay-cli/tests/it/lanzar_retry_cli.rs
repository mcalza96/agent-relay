//! RELANZAR-MOTIVO: `relay inbox lanzar --retry` refuses without a closed
//! `--causa`, with the exact usage. The usage refusal needs no mailbox
//! fixture; reaching the cause gate does (RUTA-NO-ES-BUZON: the entry
//! chokepoint only accepts mailboxes, so the gate tests provision one).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;
use std::process::Command;

fn relay(args: &[&str]) -> (i32, String, String) {
    match Command::new(PathBuf::from(env!("CARGO_BIN_EXE_relay")))
        .args(args)
        .output()
    {
        Ok(o) => (
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&o.stdout).to_string(),
            String::from_utf8_lossy(&o.stderr).to_string(),
        ),
        Err(e) => (-1, String::new(), e.to_string()),
    }
}

/// A provisioned mailbox: the retry tests must pass the inbox chokepoint
/// to reach the cause gate.
fn buzon() -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join(".relay")).unwrap();
    let root = dir.path().to_string_lossy().into_owned();
    (dir, root)
}

/// The exact usage refusing a retry without a closed cause (RETRY-CAUSA-REVISION:
/// the retry accepts the review list).
const RETRY_USAGE: &str = "usage: relay inbox lanzar ROOT --pm PM --ticket T --prompt P [--from X] [--repo R] [--linea L] [--harness H] [--modelo M] [--retry [SHA] --causa {rojo-dev|alcance-partido|bug-flujo|choque-pr|premisa-falsa|revision-alcance|revision-calidad}]";

#[test]
fn retry_without_a_cause_refuses_with_the_exact_usage() {
    // No causa: the previous request's `Devuelto` cause is inherited inside
    // `encolar`, whose refusal is the exact usage.
    let (_dir, root) = buzon();
    let (code, _, err) = relay(&[
        "inbox",
        "lanzar",
        &root,
        "--pm",
        "PM-x",
        "--ticket",
        "T-1",
        "--prompt",
        "/tmp/lejos.md",
        "--retry",
    ]);
    assert_eq!(code, 2, "{err}");
    assert_eq!(err.trim(), RETRY_USAGE, "{err}");
}

#[test]
fn retry_with_a_free_text_cause_refuses_with_the_exact_usage() {
    for raw in ["ya no", "Rojo-dev", ""] {
        let (code, _, err) = relay(&[
            "inbox",
            "lanzar",
            "/tmp/lejos",
            "--pm",
            "PM-x",
            "--ticket",
            "T-1",
            "--prompt",
            "/tmp/lejos.md",
            "--retry",
            "--causa",
            raw,
        ]);
        assert_eq!(code, 2, "{raw:?}: {err}");
        assert_eq!(err.trim(), RETRY_USAGE, "{raw:?}: {err}");
    }
}

#[test]
fn a_cause_without_retry_refuses_with_the_exact_usage() {
    let (code, _, err) = relay(&[
        "inbox",
        "lanzar",
        "/tmp/lejos",
        "--pm",
        "PM-x",
        "--ticket",
        "T-1",
        "--prompt",
        "/tmp/lejos.md",
        "--causa",
        "bug-flujo",
    ]);
    assert_eq!(code, 2, "{err}");
    assert_eq!(err.trim(), RETRY_USAGE, "{err}");
}

#[test]
fn retry_with_a_closed_cause_passes_the_cause_gate() {
    // The prompt file does not exist, so the launch fails later: anything
    // but the usage proves the closed cause was accepted.
    let (_dir, root) = buzon();
    let (code, _, err) = relay(&[
        "inbox",
        "lanzar",
        &root,
        "--pm",
        "PM-x",
        "--ticket",
        "T-1",
        "--prompt",
        "/definitely/not/here.md",
        "--retry",
        "--causa",
        "bug-flujo",
    ]);
    assert_eq!(code, 2, "{err}");
    assert!(
        !err.contains(RETRY_USAGE),
        "a closed cause passes the cause gate: {err}"
    );
    assert!(err.contains("prompt not found"), "{err}");
}

#[test]
fn retry_with_a_revision_cause_passes_the_cause_gate() {
    // RETRY-CAUSA-REVISION: rework after a `devuelve` relaunches with its
    // real cause. Same shape as above: only the gate is under test.
    let (_dir, root) = buzon();
    let (code, _, err) = relay(&[
        "inbox",
        "lanzar",
        &root,
        "--pm",
        "PM-x",
        "--ticket",
        "T-1",
        "--prompt",
        "/definitely/not/here.md",
        "--retry",
        "--causa",
        "revision-calidad",
    ]);
    assert_eq!(code, 2, "{err}");
    assert!(
        !err.contains(RETRY_USAGE),
        "a revision cause passes the cause gate: {err}"
    );
    assert!(err.contains("prompt not found"), "{err}");
}
