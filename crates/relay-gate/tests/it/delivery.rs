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
        &env(),
        &BTreeMap::new(),
        dir.path(),
        30.0,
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
        &env(),
        &BTreeMap::new(),
        dir.path(),
        30.0,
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
    let run = run_phases(&steps, dir.path(), &env(), &extra, dir.path(), 30.0).unwrap();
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
        &env(),
        &BTreeMap::new(),
        dir.path(),
        0.2,
    )
    .unwrap();
    assert!(run.timed_out);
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
        flaky_names: vec![],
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
