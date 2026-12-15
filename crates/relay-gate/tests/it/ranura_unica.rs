//! GATE-RANURA-UNICA: the gate holds one heavy slot for the whole run.
//!
//! Close criteria: with a fake slot dir of 1 slot and a 2-phase gate whose
//! phases are fake heavy commands, a second command waiting on the slot
//! never runs between phase 1 and phase 2; a phase under the held slot
//! sees `RELAY_SLOT_HELD` (so the shim skips its own wait); a red phase 1
//! frees the slot and the next waiter gets it; a timeout frees it too.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_gate::delivery::run_phases;
use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, Instant};

/// An isolated HOME whose machine limit is a single slot.
fn home_with_one_slot() -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(home.path().join(".agent-relay")).unwrap();
    std::fs::write(
        home.path().join(".agent-relay/config.toml"),
        "[resources]\nheavy_slots = 1\n",
    )
    .unwrap();
    home
}

fn env_with_home(home: &Path) -> BTreeMap<String, String> {
    let mut env: BTreeMap<String, String> = std::env::vars().collect();
    env.insert("HOME".to_string(), home.display().to_string());
    env
}

/// Poll until `path` exists; panic past `budget` instead of hanging.
fn wait_for(path: &Path, budget: Duration, what: &str) {
    let start = Instant::now();
    while !path.is_file() {
        assert!(
            start.elapsed() < budget,
            "{what}: never appeared after {budget:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

// A second command waiting on the single slot never runs between phase 1
// and phase 2: while the gate holds the slot the contender blocks, so the
// marker it would plant stays absent and phase 2 stays green. Without the
// held slot the contender would take it during phase 1 and plant the
// marker, turning phase 2 red.
#[test]
fn a_waiter_on_the_single_slot_never_runs_between_phases() {
    let home = home_with_one_slot();
    let dir = tempfile::tempdir().unwrap();
    let started = dir.path().join("empezada");
    let marker = dir.path().join("intrusa");
    let phases = vec![
        format!("touch {} && sleep 3", started.display()),
        format!("test ! -e {} && echo fase2-ok", marker.display()),
    ];
    let env = env_with_home(home.path());
    let cwd = dir.path().to_path_buf();
    let tmp = dir.path().to_path_buf();
    let gate = std::thread::spawn(move || {
        run_phases(&phases, &cwd, &env, &BTreeMap::new(), &tmp, 30.0).unwrap()
    });
    wait_for(&started, Duration::from_secs(15), "phase 1");
    // The gate took the only slot before phase 1, so this contender waits
    // for the verdict.
    let slot_dir = relay_gate::ranuras::dir_ranuras(home.path());
    let planted = marker.clone();
    let waiter = std::thread::spawn(move || {
        let taken =
            relay_gate::ranuras::take_slot(&slot_dir, 1, Duration::from_millis(50), &mut |_| {})
                .unwrap();
        std::fs::write(&planted, "").unwrap();
        drop(taken);
    });
    let run = gate.join().unwrap();
    assert_eq!(run.code, 0, "{}", run.output);
    assert!(run.output.contains("fase2-ok"), "{}", run.output);
    waiter.join().unwrap();
    assert!(
        marker.is_file(),
        "the waiter only ran after the verdict freed the slot"
    );
}

// Every phase inherits the held-slot marker through `extra`
// (`ENTORNO_SUITE` filters the environment, so this is the channel the
// in-phase shims read): the gate priority marker travels too.
#[test]
fn phases_see_the_held_slot_and_the_gate_marker() {
    let home = home_with_one_slot();
    let dir = tempfile::tempdir().unwrap();
    let phases = vec![
        "test -n \"$RELAY_SLOT_HELD\" && echo held-ok".to_string(),
        "test -n \"$RELAY_SLOT_GATE\" && echo gate-ok".to_string(),
    ];
    let run = run_phases(
        &phases,
        dir.path(),
        &env_with_home(home.path()),
        &BTreeMap::new(),
        dir.path(),
        30.0,
    )
    .unwrap();
    assert_eq!(run.code, 0, "{}", run.output);
    assert!(run.output.contains("held-ok"), "{}", run.output);
    assert!(run.output.contains("gate-ok"), "{}", run.output);
}

// A red phase 1 frees the slot: the next waiter gets it, and phase 2 never
// runs.
#[test]
fn a_red_first_phase_frees_the_slot_for_the_next_waiter() {
    let home = home_with_one_slot();
    let dir = tempfile::tempdir().unwrap();
    let started = dir.path().join("empezada");
    let next = dir.path().join("siguiente");
    let phases = vec![
        format!("touch {} && exit 3", started.display()),
        "echo nunca".to_string(),
    ];
    let env = env_with_home(home.path());
    let cwd = dir.path().to_path_buf();
    let tmp = dir.path().to_path_buf();
    let gate = std::thread::spawn(move || {
        run_phases(&phases, &cwd, &env, &BTreeMap::new(), &tmp, 30.0).unwrap()
    });
    wait_for(&started, Duration::from_secs(15), "phase 1");
    let slot_dir = relay_gate::ranuras::dir_ranuras(home.path());
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let planted = next.clone();
    std::thread::spawn(move || {
        let taken =
            relay_gate::ranuras::take_slot(&slot_dir, 1, Duration::from_millis(50), &mut |_| {})
                .unwrap();
        std::fs::write(&planted, "").unwrap();
        drop(taken);
        let _ = done_tx.send(());
    });
    let run = gate.join().unwrap();
    assert_eq!(run.code, 3, "{}", run.output);
    assert!(!run.output.contains("nunca"), "{}", run.output);
    done_rx
        .recv_timeout(Duration::from_secs(15))
        .expect("the red phase frees the slot for the next waiter");
    assert!(next.is_file());
}

// A timed-out phase frees the slot too: the guard drops on every exit.
#[test]
fn a_timeout_frees_the_slot_for_the_next_waiter() {
    let home = home_with_one_slot();
    let dir = tempfile::tempdir().unwrap();
    let phases = vec!["sleep 30".to_string()];
    let run = run_phases(
        &phases,
        dir.path(),
        &env_with_home(home.path()),
        &BTreeMap::new(),
        dir.path(),
        0.2,
    )
    .unwrap();
    assert!(run.timed_out);
    let slot_dir = relay_gate::ranuras::dir_ranuras(home.path());
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let taken =
            relay_gate::ranuras::take_slot(&slot_dir, 1, Duration::from_millis(50), &mut |_| {})
                .unwrap();
        drop(taken);
        let _ = done_tx.send(());
    });
    done_rx
        .recv_timeout(Duration::from_secs(15))
        .expect("the timeout frees the slot for the next waiter");
}
