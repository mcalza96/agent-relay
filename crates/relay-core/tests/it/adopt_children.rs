//! `proceso::adopt_children` in its own process: it waits for every child
//! of the test binary, so it must not share one with tests that wait for
//! their own children.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::process::Command;
use std::time::{Duration, Instant};

/// Whether `pid` is a zombie or alive (`ps` lists it at all).
fn listed(pid: u32) -> bool {
    Command::new("ps")
        .args(["-o", "pid=", "-p", &pid.to_string()])
        .output()
        .map(|o| !String::from_utf8_lossy(&o.stdout).trim().is_empty())
        .unwrap_or(false)
}

/// Whether `pid` is a zombie (`ps` state starts with `Z`).
fn zombie(pid: u32) -> bool {
    Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().starts_with('Z'))
        .unwrap_or(false)
}

#[test]
fn a_child_nobody_waits_for_is_reaped_once_adopted() {
    // The handle is dropped without a wait: the image that spawned it is gone.
    let pid = Command::new("true").spawn().unwrap().id();
    let vivo = Command::new("sleep").arg("1").spawn().unwrap().id();
    let hasta = Instant::now() + Duration::from_secs(10);
    // Let the first child finish into a zombie before adopting.
    while Instant::now() < hasta && !zombie(pid) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let adoptados = relay_core::proceso::adopt_children();
    assert!(
        adoptados >= 2,
        "both orphaned children were taken: {adoptados}"
    );
    assert!(
        !listed(pid),
        "the finished child no longer lingers as a zombie"
    );
    // The live one has a waiting thread now: it is reaped when it ends.
    let hasta = Instant::now() + Duration::from_secs(10);
    while listed(vivo) && Instant::now() < hasta {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!listed(vivo), "the live child is reaped when it exits");
}
