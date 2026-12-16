//! Temporary LIVIANO-SIN-RANURA before/after measurement (deleted before delivery).
#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_gate::delivery::run_phases;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

fn env_with_home(home: &std::path::Path) -> BTreeMap<String, String> {
    let mut env: BTreeMap<String, String> = std::env::vars().collect();
    env.insert("HOME".to_string(), home.display().to_string());
    env
}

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

fn gate_markers(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .is_some_and(|n| n.to_string_lossy().starts_with(".espera-gate-"))
                })
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn medicion_antes_despues_con_ranura_ocupada() {
    let previous_held = std::env::var_os(relay_gate::ranuras::HELD_ENV);
    std::env::remove_var(relay_gate::ranuras::HELD_ENV);
    let home = home_with_one_slot();
    let slot_dir = relay_gate::ranuras::dir_ranuras(home.path());
    let holder = relay_gate::ranuras::take_slot(&slot_dir, 1, Duration::from_millis(10), &mut |_| {
        panic!("the holder takes the free slot at once")
    })
    .unwrap();

    // AFTER (current registrar-pr path: gate = false): no wait, no marker.
    let dir = tempfile::tempdir().unwrap();
    let inicio = Instant::now();
    let run = run_phases(
        &["true".to_string()],
        dir.path(),
        &env_with_home(home.path()),
        &BTreeMap::new(),
        dir.path(),
        30.0,
        false,
    )
    .unwrap();
    let despues = inicio.elapsed();
    println!(
        "AFTER (dev run, gate=false): code={} elapsed={despues:?} markers={}",
        run.code,
        gate_markers(&slot_dir).len()
    );
    assert_eq!(run.code, 0);

    // BEFORE (old unconditional gate hold: gate = true): waits with priority marker.
    let dir2 = tempfile::tempdir().unwrap();
    let dir2p = dir2.path().to_path_buf();
    let env2 = env_with_home(home.path());
    let slot_dir2 = slot_dir.clone();
    let waiting = std::thread::spawn(move || {
        let inicio = Instant::now();
        let run = run_phases(
            &["true".to_string()],
            &dir2p,
            &env2,
            &BTreeMap::new(),
            &dir2p,
            30.0,
            true,
        )
        .unwrap();
        (inicio.elapsed(), run.code)
    });
    // Give the gate waiter time to announce itself, then confirm the marker.
    std::thread::sleep(Duration::from_secs(3));
    let markers = gate_markers(&slot_dir);
    println!(
        "BEFORE (gate run, gate=true): markers while waiting = {}",
        markers.len()
    );
    assert!(!markers.is_empty(), "old path waits as a gate waiter");
    drop(holder); // free the slot: the old path proceeds only now.
    let (elapsed, code) = waiting.join().unwrap();
    println!(
        "BEFORE (gate run, gate=true): code={code} elapsed={elapsed:?} markers after={}",
        gate_markers(&slot_dir2).len()
    );
    assert_eq!(code, 0);
    assert!(
        elapsed >= Duration::from_secs(3),
        "old path waited on the held slot: {elapsed:?}"
    );
    assert!(despues < Duration::from_secs(10));

    match previous_held {
        Some(v) => std::env::set_var(relay_gate::ranuras::HELD_ENV, v),
        None => std::env::remove_var(relay_gate::ranuras::HELD_ENV),
    }
}
