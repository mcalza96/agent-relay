//! `relay resolve` through the binary: `main` hands `run` the arguments after
//! the subcommand, so the three positionals must reach the resolver.

use std::process::Command;

/// The `relay` binary with its machine registry isolated (the testkit
/// constructor is the only one a test may use).
fn relay_cmd() -> Command {
    relay_core::testkit::bin::relay!()
}

#[test]
fn the_three_positionals_reach_the_resolver() {
    let tmp = tempfile::tempdir().unwrap();
    let inbox = tmp.path().join("inbox");
    std::fs::create_dir_all(&inbox).unwrap();
    let out = relay_cmd()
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
    let out = relay_cmd()
        .args(["resolve", "inbox", "NOPE--1"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("usage:"));
}
