//! Temporary LIVIANO-SIN-RANURA before/after measurement (dropped before
//! delivery; the log is kept for the report).
#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_gate::delivery::run_phases;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

fn env_with_home(home: &std::path::Path) -> BTreeMap<String, String> {
    let mut env: BTreeMap<String, String> = std::env::vars().collect();
    env.insert("HOME".to_string(), home.display().to_string());
    env.insert(
        "AGENT_RELAY_DIR".to_string(),
        home.join(".agent-relay").display().to_string(),
    );
    env
}

fn markers(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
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
fn medicion_before_after_con_ranura_ocupada() {
    let previous_held = std::env::var_os(relay_gate::ranuras::HELD_ENV);
    std::env::remove_var(relay_gate::ranuras::HELD_ENV);
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(home.path().join(".agent-relay")).unwrap();
    std::fs::write(
        home.path().join(".agent-relay/config.toml"),
        "[resources]\nheavy_slots = 1\n",
    )
    .unwrap();
    let slot_dir = relay_gate::ranuras::dir_ranuras(&home.path().join(".agent-relay"));
    let holder = relay_gate::ranuras::take_slot(
        &slot_dir,
        1,
        Duration::from_millis(10),
        &mut |_| panic!("the holder takes the free slot at once"),
    )
    .unwrap();

    // AFTER: the registrar-pr path (dev run, gate = false) with the slot held.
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
    let tardo = inicio.elapsed();
    println!("AFTER (dev run, slot held): code={} took {tardo:?}", run.code);
    assert_eq!(run.code, 0);
    assert!(
        tardo < Duration::from_secs(10),
        "dev run must not wait on the held slot"
    );
    assert!(markers(&slot_dir).is_empty(), "dev run leaves no marker");

    // BEFORE: the old registrar-pr path (gate run, gate = true) with the slot held.
    let dir2 = tempfile::tempdir().unwrap();
    let dir2_path = dir2.path().to_path_buf();
    let env = env_with_home(home.path());
    let inicio = Instant::now();
    let waiting = std::thread::spawn(move || {
        run_phases(
            &["true".to_string()],
            &dir2_path,
            &env,
            &BTreeMap::new(),
            &dir2_path,
            30.0,
            true,
        )
    });
    let limite = Instant::now() + Duration::from_secs(5);
    let mut saw_marker = false;
    loop {
        if !markers(&slot_dir).is_empty() {
            saw_marker = true;
        }
        if waiting.is_finished() {
            break;
        }
        assert!(
            Instant::now() < limite,
            "the gate run should still be waiting"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let waited = inicio.elapsed();
    if waiting.is_finished() {
        println!("BEFORE (gate run, slot held): unexpectedly finished in {waited:?}");
    } else {
        println!("BEFORE (gate run, slot held): still waiting after {waited:?}");
    }
    assert!(saw_marker, "the gate run announces itself with a marker");
    assert!(!waiting.is_finished(), "the old path waits on the held slot");
    drop(holder);
    let run = waiting.join().unwrap().unwrap();
    println!(
        "BEFORE (gate run, slot freed): finished with code={} total {:?}",
        run.code,
        inicio.elapsed()
    );
    assert_eq!(run.code, 0);
    assert!(markers(&slot_dir).is_empty());

    match previous_held {
        Some(value) => std::env::set_var(relay_gate::ranuras::HELD_ENV, value),
        None => std::env::remove_var(relay_gate::ranuras::HELD_ENV),
    }
}
