//! `relay resolve` through the binary: `main` hands `run` the arguments after
//! the subcommand, so the three positionals must reach the resolver.

use std::path::Path;
use std::process::Command;

fn relay_bin() -> std::path::PathBuf {
    std::env::var("CARGO_BIN_EXE_relay")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/debug/relay"))
}

#[test]
fn the_three_positionals_reach_the_resolver() {
    let tmp = tempfile::tempdir().unwrap();
    let inbox = tmp.path().join("inbox");
    std::fs::create_dir_all(&inbox).unwrap();
    let out = Command::new(relay_bin())
        .args(["resolve", &inbox.to_string_lossy(), "NOPE--1", "approve"])
        .env("AGENT_RELAY_DIR", tmp.path().join("casa"))
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!stderr.contains("usage:"), "{stderr}");
    assert_ne!(out.status.code(), Some(2), "{stderr}");
}

#[test]
fn a_missing_action_still_prints_the_usage() {
    let out = Command::new(relay_bin())
        .args(["resolve", "inbox", "NOPE--1"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("usage:"));
}
