//! Delivery gate (GATE-DELIVER-NATIVE): replaces the Python tests of
//! `_gate_incremental` (fail-fast phases, JUnit warnings, row keys, log stem).
#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_gate::delivery::{
    from_tool, iso_utc, junit_warnings, log_stem, phases, profile, quick_phases, row, run_phases,
    time_warnings, RowHead,
};
use relay_gate::junit::{Slow, Summary};
use serde_json::json;
use std::collections::BTreeMap;

fn env() -> BTreeMap<String, String> {
    std::env::vars().collect()
}

/// The process environment with `HOME` pointed at `home` and the machine
/// registry at `home/.agent-relay`: the gate reads its slot budget from the
/// registry its phases inherit, so tests hold fake slots instead of the
/// machine ones.
fn env_with_home(home: &std::path::Path) -> BTreeMap<String, String> {
    let mut env = env();
    env.insert("HOME".to_string(), home.display().to_string());
    env.insert(
        "AGENT_RELAY_DIR".to_string(),
        home.join(".agent-relay").display().to_string(),
    );
    env
}

#[test]
fn a_list_is_one_phase_per_element_and_text_is_one() {
    assert_eq!(phases(&json!(["a", "b"])), vec!["a", "b"]);
    assert_eq!(phases(&json!("a && b")), vec!["a && b"]);
    assert!(phases(&json!(null)).is_empty());
    let mixto = json!([{ "cmd": "cargo fmt --check", "quick": true }, "lenta"]);
    assert_eq!(
        phases(&mixto),
        vec!["cargo fmt --check".to_string(), "lenta".to_string()]
    );
    assert_eq!(quick_phases(&mixto), vec!["cargo fmt --check".to_string()]);
    assert!(quick_phases(&json!(["a", "b"])).is_empty());
    assert!(quick_phases(&json!("a")).is_empty());
}

#[test]
fn the_first_red_phase_stops_the_run_and_is_named() {
    let dir = tempfile::tempdir().unwrap();
    let steps = vec![
        "echo uno".to_string(),
        "exit 3".to_string(),
        "echo nunca".to_string(),
    ];
    let run = run_phases(
        &steps,
        dir.path(),
        &env_with_home(dir.path()),
        &BTreeMap::new(),
        dir.path(),
        30.0,
        true,
    )
    .unwrap();
    assert_eq!(run.code, 3);
    assert!(!run.timed_out);
    assert!(run.output.contains("uno"));
    assert!(!run.output.contains("nunca"));
    assert!(run.output.contains("[fase-roja] exit 3"));
}

#[test]
fn a_stdout_only_red_keeps_its_output_after_the_marker() {
    // DELIVER-NATIVE-UNBLOCK C7: a `cargo fmt --check` diff (stdout only)
    // stays in the gate log, after `[fase-roja]`.
    let dir = tempfile::tempdir().unwrap();
    let steps = vec!["printf 'Diff in x.rs\\n'; exit 1".to_string()];
    let run = run_phases(
        &steps,
        dir.path(),
        &env_with_home(dir.path()),
        &BTreeMap::new(),
        dir.path(),
        30.0,
        true,
    )
    .unwrap();
    assert_eq!(run.code, 1);
    let marca = run.output.find("[fase-roja]").expect("marker");
    let diff = run.output.find("Diff in x.rs").expect("failing output");
    assert!(marca < diff, "{}", run.output);
}

#[test]
fn green_phases_pass_the_extra_environment() {
    let dir = tempfile::tempdir().unwrap();
    let extra = BTreeMap::from([("GATE_HEAD".to_string(), "abc".to_string())]);
    let steps = vec!["echo head=$GATE_HEAD".to_string()];
    let run = run_phases(
        &steps,
        dir.path(),
        &env_with_home(dir.path()),
        &extra,
        dir.path(),
        30.0,
        true,
    )
    .unwrap();
    assert_eq!(run.code, 0);
    assert!(run.output.contains("head=abc"));
}

#[test]
fn a_phase_past_the_timeout_is_a_timeout_not_a_red() {
    let dir = tempfile::tempdir().unwrap();
    let steps = vec!["sleep 5".to_string()];
    let run = run_phases(
        &steps,
        dir.path(),
        &env_with_home(dir.path()),
        &BTreeMap::new(),
        dir.path(),
        0.2,
        true,
    )
    .unwrap();
    assert!(run.timed_out);
}

/// An isolated home whose machine limit is a single slot.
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

#[test]
fn the_gate_holds_one_slot_across_both_phases() {
    use std::sync::mpsc;
    use std::time::Duration;
    let home = home_with_one_slot();
    let dir = tempfile::tempdir().unwrap();
    let phase1 = dir.path().join("phase1.done");
    let phase2 = dir.path().join("phase2.done");
    // Each phase announces itself, then holds the run a while: a gate that
    // dropped the slot between phases would let the waiter in before the
    // second phase ends.
    let phases = vec![
        format!("touch {} && sleep 1", phase1.display()),
        format!("sleep 1 && touch {}", phase2.display()),
    ];
    let env = env_with_home(home.path());
    // The waiter starts once phase 1 runs, then blocks on the only slot.
    // It must announce its wait and only get in after phase 2 ended.
    let slot_dir = relay_gate::ranuras::dir_ranuras(&home.path().join(".agent-relay"));
    let (tx, rx) = mpsc::channel::<(bool, bool)>();
    let waiter = std::thread::spawn(move || {
        while !phase1.is_file() {
            std::thread::sleep(Duration::from_millis(20));
        }
        let mut waited = false;
        let slot =
            relay_gate::ranuras::take_slot(&slot_dir, 1, Duration::from_millis(10), &mut |_| {
                waited = true;
            })
            .unwrap();
        let after_phase2 = phase2.is_file();
        tx.send((waited, after_phase2)).unwrap();
        drop(slot);
    });
    let run = run_phases(
        &phases,
        dir.path(),
        &env,
        &BTreeMap::new(),
        dir.path(),
        30.0,
        true,
    )
    .unwrap();
    assert_eq!(run.code, 0);
    assert!(
        !run.output.contains("esperando una ranura pesada"),
        "the free slot is taken at once, no wait: {}",
        run.output
    );
    waiter.join().unwrap();
    let (waited, after_phase2) = rx.recv_timeout(Duration::from_secs(30)).unwrap();
    assert!(waited, "the waiter must block on the held slot");
    assert!(
        after_phase2,
        "the waiter must only get in after phase 2 ended"
    );
}

#[test]
fn a_phase_sees_the_held_slot_like_the_shim_does() {
    let home = home_with_one_slot();
    let dir = tempfile::tempdir().unwrap();
    // The shim (`relay recursos slot`) runs straight through when
    // RELAY_SLOT_HELD is set; the phase below is that same check.
    let phases = vec!["test -n \"$RELAY_SLOT_HELD\"".to_string()];
    let run = run_phases(
        &phases,
        dir.path(),
        &env_with_home(home.path()),
        &BTreeMap::new(),
        dir.path(),
        30.0,
        true,
    )
    .unwrap();
    assert_eq!(
        run.code, 0,
        "phases must inherit RELAY_SLOT_HELD=1: {run:?}"
    );
}

#[test]
fn a_run_under_an_held_slot_does_not_take_a_second_one() {
    let home = home_with_one_slot();
    let dir = tempfile::tempdir().unwrap();
    // A caller that already holds a slot marks it in `extra`: the run passes
    // the marker through without taking (with one slot, a second take would
    // wait on itself).
    let extra = BTreeMap::from([(relay_gate::ranuras::HELD_ENV.to_string(), "1".to_string())]);
    let phases = vec!["test -n \"$RELAY_SLOT_HELD\"".to_string()];
    let run = run_phases(
        &phases,
        dir.path(),
        &env_with_home(home.path()),
        &extra,
        dir.path(),
        30.0,
        true,
    )
    .unwrap();
    assert_eq!(
        run.code, 0,
        "the held marker must reach the phases: {run:?}"
    );
}

#[test]
fn a_red_first_phase_frees_the_slot_for_the_next_waiter() {
    use std::time::Duration;
    let home = home_with_one_slot();
    let dir = tempfile::tempdir().unwrap();
    let phases = vec!["exit 3".to_string(), "echo never".to_string()];
    let run = run_phases(
        &phases,
        dir.path(),
        &env_with_home(home.path()),
        &BTreeMap::new(),
        dir.path(),
        30.0,
        true,
    )
    .unwrap();
    assert_eq!(run.code, 3);
    // The gate dropped its slot on the red: the next waiter takes it at once.
    // A sibling test's phase child can hold an inherited duplicate of this
    // very lock file across its fork-exec window (same open description: the
    // close on our drop only frees the lock once the child execs past
    // CLOEXEC), so one poll round may report a wait under a parallel suite.
    // That noise is milliseconds; a leaked slot would hold back this
    // blocking take for the whole deadline instead.
    let inicio = std::time::Instant::now();
    let mut waited = false;
    let slot = relay_gate::ranuras::take_slot(
        &relay_gate::ranuras::dir_ranuras(&home.path().join(".agent-relay")),
        1,
        Duration::from_millis(10),
        &mut |_| waited = true,
    )
    .unwrap();
    assert!(
        !waited || inicio.elapsed() < Duration::from_secs(2),
        "the red run must have freed the slot (transient fork-exec noise is ms-scale)"
    );
    assert_eq!(slot.indice, 0);
    drop(slot);
}

#[test]
fn a_timed_out_run_frees_the_slot_for_the_next_waiter() {
    use std::time::Duration;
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
        true,
    )
    .unwrap();
    assert!(run.timed_out);
    // The timeout drops the guard: the next waiter takes the slot at once
    // (same fork-exec noise tolerance as the red-run test above: a sibling
    // phase child in flight may cost one poll round, never the deadline).
    let inicio = std::time::Instant::now();
    let mut waited = false;
    let slot = relay_gate::ranuras::take_slot(
        &relay_gate::ranuras::dir_ranuras(&home.path().join(".agent-relay")),
        1,
        Duration::from_millis(10),
        &mut |_| waited = true,
    )
    .unwrap();
    assert!(
        !waited || inicio.elapsed() < Duration::from_secs(2),
        "the timed-out run must have freed the slot"
    );
    assert_eq!(slot.indice, 0);
    drop(slot);
}

/// Serializes the tests that mutate the process-wide held marker: Rust
/// runs the tests of one binary in parallel threads sharing one
/// environment, so an ambient `RELAY_SLOT_HELD` set by one test would leak
/// into another without this.
static AMBIENT_MARKER_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn a_nested_run_on_the_held_dir_reuses_it_instead_of_waiting() {
    use std::time::Duration;
    let _guard = AMBIENT_MARKER_LOCK.lock().unwrap();
    let home = home_with_one_slot();
    // The ancestor holds the only slot of this dir (same file lock an
    // outer gate run would hold while its phases run their tests).
    let ancestor = relay_gate::ranuras::take_slot(
        &relay_gate::ranuras::dir_ranuras(&home.path().join(".agent-relay")),
        1,
        Duration::from_millis(10),
        &mut |_| panic!("the ancestor takes the free slot at once"),
    )
    .unwrap();
    // A nested gate process inherits the held marker ambiently while
    // resolving the same slot dir: taking it would wait on our own hold
    // forever, so the nested run must reuse it and finish at once.
    let previous = std::env::var_os(relay_gate::ranuras::HELD_ENV);
    // The static lock above serializes every process-env mutation
    // of this marker in this test binary.
    std::env::set_var(relay_gate::ranuras::HELD_ENV, "1");
    let dir = tempfile::tempdir().unwrap();
    let run = run_phases(
        &["true".to_string()],
        dir.path(),
        &env_with_home(home.path()),
        &BTreeMap::new(),
        dir.path(),
        5.0,
        true,
    )
    .unwrap();
    // Restore the ambient marker instead of clearing it: under an outer
    // gate the whole suite inherits `RELAY_SLOT_HELD=1`.
    match previous {
        Some(value) => std::env::set_var(relay_gate::ranuras::HELD_ENV, value),
        None => std::env::remove_var(relay_gate::ranuras::HELD_ENV),
    }
    drop(ancestor);
    assert_eq!(
        run.code, 0,
        "the nested run must reuse the held slot: {run:?}"
    );
    assert!(
        !run.output.contains("esperando una ranura pesada"),
        "the nested run must not wait on its own hold: {}",
        run.output
    );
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

// LIVIANO-SIN-RANURA: a dev run holds no slot, so it never waits on a held
// one and never announces itself as a gate.
#[test]
fn a_dev_run_takes_no_slot_and_leaves_no_gate_marker() {
    use std::time::{Duration, Instant};
    // Like AMBIENT_MARKER_LOCK below: the nested test sets the process-wide
    // held marker, which would make this run reuse an ancestor hold instead
    // of proving it takes none.
    let _ambient = AMBIENT_MARKER_LOCK.lock().unwrap();
    let previous_held = std::env::var_os(relay_gate::ranuras::HELD_ENV);
    std::env::remove_var(relay_gate::ranuras::HELD_ENV);
    let home = home_with_one_slot();
    let slot_dir = relay_gate::ranuras::dir_ranuras(&home.path().join(".agent-relay"));
    let holder = relay_gate::ranuras::take_slot(&slot_dir, 1, Duration::from_millis(10), &mut |_| {
        panic!("the holder takes the free slot at once")
    })
    .unwrap();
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
    assert_eq!(run.code, 0, "{run:?}");
    assert!(
        inicio.elapsed() < Duration::from_secs(10),
        "a dev run with no build must not wait on the held slot"
    );
    assert!(
        !run.output.contains("esperando una ranura pesada"),
        "no wait happened: {}",
        run.output
    );
    assert!(
        gate_markers(&slot_dir).is_empty(),
        "a dev run leaves no gate wait marker"
    );
    drop(holder);
    assert!(
        gate_markers(&slot_dir).is_empty(),
        "nothing lingers after a dev run"
    );
    match previous_held {
        Some(value) => std::env::set_var(relay_gate::ranuras::HELD_ENV, value),
        None => std::env::remove_var(relay_gate::ranuras::HELD_ENV),
    }
}

// LIVIANO-SIN-RANURA: only a gate phase run waits with gate priority, so
// only it leaves a `.espera-gate-*` marker behind.
#[test]
fn only_a_gate_run_leaves_a_gate_wait_marker() {
    use std::time::Duration;
    // Serialized with the nested ambient-marker test (see above): an
    // ambient held marker would make this run reuse an ancestor hold and
    // never announce itself.
    let _ambient = AMBIENT_MARKER_LOCK.lock().unwrap();
    let previous_held = std::env::var_os(relay_gate::ranuras::HELD_ENV);
    std::env::remove_var(relay_gate::ranuras::HELD_ENV);
    let home = home_with_one_slot();
    let slot_dir = relay_gate::ranuras::dir_ranuras(&home.path().join(".agent-relay"));
    let holder = relay_gate::ranuras::take_slot(&slot_dir, 1, Duration::from_millis(10), &mut |_| {
        panic!("the holder takes the free slot at once")
    })
    .unwrap();
    let env = env_with_home(home.path());
    let dir = tempfile::tempdir().unwrap();
    let dir_path = dir.path().to_path_buf();
    let waiting = std::thread::spawn(move || {
        run_phases(
            &["true".to_string()],
            &dir_path,
            &env,
            &BTreeMap::new(),
            &dir_path,
            30.0,
            true,
        )
    });
    let limite = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        if !gate_markers(&slot_dir).is_empty() {
            break;
        }
        assert!(
            std::time::Instant::now() < limite,
            "the waiting gate never announced itself"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(holder);
    let run = waiting.join().unwrap().unwrap();
    assert_eq!(run.code, 0, "{run:?}");
    assert!(
        gate_markers(&slot_dir).is_empty(),
        "the marker goes away on acquisition"
    );
    match previous_held {
        Some(value) => std::env::set_var(relay_gate::ranuras::HELD_ENV, value),
        None => std::env::remove_var(relay_gate::ranuras::HELD_ENV),
    }
}

#[test]
fn a_script_the_tree_lacks_comes_from_the_tool() {
    let tree = tempfile::tempdir().unwrap();
    let tool = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tool.path().join("adapters/gate")).unwrap();
    std::fs::write(tool.path().join("adapters/gate/run.py"), "").unwrap();
    std::fs::create_dir_all(tree.path().join("own")).unwrap();
    std::fs::write(tree.path().join("own/x.sh"), "").unwrap();
    let out = from_tool(
        "python3 adapters/gate/run.py --junit r.xml && sh own/x.sh",
        tree.path(),
        tool.path(),
    );
    let expected = tool
        .path()
        .join("adapters/gate/run.py")
        .display()
        .to_string();
    assert!(out.contains(&expected), "{out}");
    assert!(out.ends_with("sh own/x.sh"), "{out}");
}

#[test]
fn the_parallel_profile_travels_only_when_well_formed() {
    let good =
        "x\n[paralelo] junit unido: 3 perfil={\"workers\":{\"0\":1},\"modulos\":{\"m\":2}}\n";
    assert_eq!(profile(good).unwrap()["modulos"]["m"], 2);
    assert!(profile("[paralelo] junit unido: perfil={\"workers\":1}").is_none());
    assert!(profile("nothing").is_none());
}

fn summary(tests: usize, fallos: usize) -> Summary {
    Summary {
        tests,
        fallos,
        fallidos: fallos,
        errores: 0,
        saltados: 0,
        nombres: vec![],
        conocidos: vec![],
        errores_mensajes: vec![],
        flaky: 1,
        lentos: vec![Slow {
            nombre: "t".to_string(),
            segundos: 12.0,
        }],
    }
}

#[test]
fn junit_warnings_name_empty_failing_flaky_and_slow() {
    let warnings = junit_warnings(&summary(0, 2), 0.0, 10.0);
    assert!(warnings.contains(&"el JUnit no trae ningún test".to_string()));
    assert!(warnings.contains(&"gate verde con 2 tests fallando en el JUnit".to_string()));
    assert!(warnings.contains(&"flaky: 1".to_string()));
    assert!(warnings.contains(&"1 tests sobre 10 s: t (12.0 s)".to_string()));
}

#[test]
fn time_warning_needs_the_whole_window_over_the_cap() {
    let history = BTreeMap::from([
        ("slow".to_string(), vec![1.0, 20.0, 30.0, 40.0, 50.0]),
        ("short".to_string(), vec![50.0; 4]),
        ("fast".to_string(), vec![1.0; 5]),
    ]);
    assert_eq!(
        time_warnings(&history, 5, 10.0),
        vec!["slow: mediana 30 ms en 5 corridas sobre 10 ms"]
    );
}

#[test]
fn the_row_start_is_iso_and_names_the_log() {
    assert_eq!(iso_utc(0), "1970-01-01T00:00:00+00:00");
    assert_eq!(iso_utc(1_764_979_200), "2025-12-06T00:00:00+00:00");
    assert_eq!(
        log_stem("0123456789abcdef", "2026-12-05T23:53:36+00:00"),
        "0123456789ab-20261205235336"
    );
}

#[test]
fn the_row_keeps_the_book_keys_and_the_dev_sha() {
    let head = RowHead {
        sha: "s".to_string(),
        sha_dev: Some("d".to_string()),
        class: "mejora".to_string(),
        ..RowHead::default()
    };
    let row = row(&head, "ok-incremental", 0);
    assert_eq!(row["etapa"], "entrega");
    assert_eq!(row["modo"], "incremental");
    assert_eq!(row["duracion_s"], 1);
    assert_eq!(row["sha_dev"], "d");
    assert_eq!(row["salida_por_hilo"], true);
}

// TEMPORARY LIVIANO-SIN-RANURA before/after measurement (dropped before
// delivery; the log is kept for the report).
#[test]
fn temporary_before_after_measurement_with_held_slot() {
    use std::time::{Duration, Instant};
    let _ambient = AMBIENT_MARKER_LOCK.lock().unwrap();
    let previous_held = std::env::var_os(relay_gate::ranuras::HELD_ENV);
    std::env::remove_var(relay_gate::ranuras::HELD_ENV);
    let home = home_with_one_slot();
    let slot_dir = relay_gate::ranuras::dir_ranuras(&home.path().join(".agent-relay"));
    let holder = relay_gate::ranuras::take_slot(&slot_dir, 1, Duration::from_millis(10), &mut |_| {
        panic!("the holder takes the free slot at once")
    })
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
    println!(
        "AFTER (dev run, slot held): code={} took {:?}",
        run.code,
        inicio.elapsed()
    );
    assert_eq!(run.code, 0);
    assert!(gate_markers(&slot_dir).is_empty());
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
        if !gate_markers(&slot_dir).is_empty() {
            saw_marker = true;
        }
        if waiting.is_finished() {
            break;
        }
        assert!(Instant::now() < limite, "the gate run should still wait");
        std::thread::sleep(Duration::from_millis(20));
    }
    if waiting.is_finished() {
        println!("BEFORE (gate run, slot held): finished in {:?}", inicio.elapsed());
    } else {
        println!("BEFORE (gate run, slot held): still waiting after {:?}", inicio.elapsed());
    }
    assert!(saw_marker, "the gate run announces itself with a marker");
    assert!(!waiting.is_finished(), "the old path waits on the held slot");
    drop(holder);
    let run = waiting.join().unwrap().unwrap();
    println!(
        "BEFORE (gate run, slot freed): code={} total {:?}",
        run.code,
        inicio.elapsed()
    );
    assert_eq!(run.code, 0);
    match previous_held {
        Some(value) => std::env::set_var(relay_gate::ranuras::HELD_ENV, value),
        None => std::env::remove_var(relay_gate::ranuras::HELD_ENV),
    }
}
