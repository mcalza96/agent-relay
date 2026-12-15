//! GATE-RANURA-UNICA: one delivery holds one heavy slot for all its phases.
//!
//! The gate takes the slot before phase 1 and drops it after the last
//! phase, the first red, or a timeout. A second waiter never runs between
//! two phases, every phase sees `RELAY_SLOT_HELD=1`, and a red or timed-out
//! run frees the slot at once.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_gate::delivery::run_phases_with_slots;
use relay_gate::ranuras::{hay_titular, take_slot_como};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

fn env() -> BTreeMap<String, String> {
    std::env::vars().collect()
}

fn wait_until_held(dir: &std::path::Path) {
    let start = Instant::now();
    while !hay_titular(dir) {
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "the gate never took its hold"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

// A second waiter never runs between phase 1 and phase 2: with a fake slot
// dir of one slot and a two-phase gate, a dev waiter that starts while phase
// 1 runs still waits, and only takes the slot once the whole run is done.
#[test]
fn no_other_waiter_runs_between_phases() {
    let slots = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let dir = slots.path().to_path_buf();
    let cwd = work.path().to_path_buf();
    let tmp = work.path().to_path_buf();

    let phases = vec![
        "echo phase-one; sleep 0.8".to_string(),
        "echo phase-two; sleep 0.4".to_string(),
    ];
    let run = std::thread::spawn(move || {
        run_phases_with_slots(&phases, &cwd, &env(), &BTreeMap::new(), &tmp, 30.0, &dir, 1)
            .unwrap()
    });

    wait_until_held(slots.path());
    let dir_waiter = slots.path().to_path_buf();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut announced = false;
        let slot = take_slot_como(
            &dir_waiter,
            1,
            false,
            Duration::from_millis(10),
            &mut |_| announced = true,
        )
        .unwrap();
        let _ = tx.send(announced);
        drop(slot);
    });

    // Phase 2 starts 0.8 s into a 1.2 s run: at 0.9 s the run still holds
    // the only slot, so the waiter must still be waiting.
    std::thread::sleep(Duration::from_millis(900));
    assert!(
        rx.try_recv().is_err(),
        "a second waiter ran between phase 1 and phase 2"
    );

    let run = run.join().unwrap();
    assert_eq!(run.code, 0);
    let one = run.output.find("phase-one").unwrap();
    let two = run.output.find("phase-two").unwrap();
    assert!(one < two, "phases run in order: {}", run.output);

    let announced = rx.recv_timeout(Duration::from_secs(15)).unwrap();
    assert!(
        announced,
        "the waiter must have announced its wait for the held slot"
    );
}

// Every phase runs with the held slot visible: the shim filters the
// environment through ENTORNO_SUITE, so this is how it sees a slot already
// held and skips waiting for a second one.
#[test]
fn phases_see_the_held_slot() {
    let slots = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let run = run_phases_with_slots(
        &["echo held=$RELAY_SLOT_HELD".to_string()],
        work.path(),
        &env(),
        &BTreeMap::new(),
        work.path(),
        30.0,
        slots.path(),
        1,
    )
    .unwrap();
    assert_eq!(run.code, 0);
    assert!(
        run.output.contains("held=1"),
        "phase output carries the held marker: {}",
        run.output
    );
}

// A red phase 1 frees the slot: the next waiter takes it at once.
#[test]
fn a_red_first_phase_frees_the_slot() {
    let slots = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let run = run_phases_with_slots(
        &["exit 3".to_string(), "echo never".to_string()],
        work.path(),
        &env(),
        &BTreeMap::new(),
        work.path(),
        30.0,
        slots.path(),
        1,
    )
    .unwrap();
    assert_eq!(run.code, 3);
    assert!(!run.output.contains("never"));

    let mut announced = false;
    let slot = take_slot_como(
        slots.path(),
        1,
        false,
        Duration::from_millis(10),
        &mut |_| announced = true,
    )
    .unwrap();
    assert!(
        !announced,
        "the red run must have freed the slot: the next waiter takes it at once"
    );
    drop(slot);
}

// A timed-out run frees the slot too.
#[test]
fn a_timed_out_run_frees_the_slot() {
    let slots = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let run = run_phases_with_slots(
        &["sleep 30".to_string()],
        work.path(),
        &env(),
        &BTreeMap::new(),
        work.path(),
        0.3,
        slots.path(),
        1,
    )
    .unwrap();
    assert!(run.timed_out);

    let mut announced = false;
    let slot = take_slot_como(
        slots.path(),
        1,
        false,
        Duration::from_millis(10),
        &mut |_| announced = true,
    )
    .unwrap();
    assert!(
        !announced,
        "the timed-out run must have freed the slot"
    );
    drop(slot);
}
