//! TIEMPOS-SIN-TESTS: a `relay` run with `AGENT_RELAY_DIR` on a temp dir
//! leaves its timing line there, never in `HOME/.agent-relay`.
//!
//! This test pins both variables explicitly on the child command, so it
//! does not depend on the nextest setup binary (`relay-test-setup`)
//! that isolates the rest of the suite: the override wins over any inherited
//! value. `verificar --help` is the probe: it is exempt from the skill
//! freshness gate, touches no checkout, and still goes through
//! `tiempos::empezar`/`salir`, so exactly one timing line is appended.

#![allow(clippy::expect_used)]
#![allow(clippy::unwrap_used)]

use std::path::PathBuf;
use std::process::Command;

fn binary() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_relay"))
}

#[test]
fn timing_line_lands_in_agent_relay_dir_not_home() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let machine = scratch.path().join("machine");
    let home = scratch.path().join("home");
    std::fs::create_dir_all(&home).expect("home dir");

    let output = Command::new(binary())
        .arg("verificar")
        .arg("--help")
        .current_dir(scratch.path())
        .env("AGENT_RELAY_DIR", &machine)
        .env("HOME", &home)
        .output()
        .expect("relay binary runs");
    // `--help` is answered by the single dispatch: exit 0, no execution.
    assert_eq!(output.status.code(), Some(0));

    let timings = machine.join("tiempos.jsonl");
    let body = std::fs::read_to_string(&timings).expect("timing line in AGENT_RELAY_DIR");
    assert!(
        body.lines()
            .any(|line| line.contains("\"cmd\":\"verificar\"")),
        "expected a verificar line in {timings:?}: {body}"
    );
    // TIEMPOS-CON-ARGS: the line names the subcommand and flags it ran;
    // `--help` exits 0 from the single dispatch, so no error class.
    let linea: serde_json::Value =
        serde_json::from_str(body.lines().next().expect("one line")).expect("line is JSON");
    assert_eq!(linea["args"], "verificar --help");

    let leaked = home.join(".agent-relay").join("tiempos.jsonl");
    assert!(!leaked.exists(), "timing line leaked into HOME: {leaked:?}");
}
