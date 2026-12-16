#![allow(clippy::expect_used, clippy::unwrap_used)]

//! Characterization of the deleted Python gate adapters
//! (`adapters/gate/python_unittest.py`, `python_parallel.py`) against
//! Python fixture projects: discovery, serial run, parallel run and
//! failure reporting, with the JUnit counts the Python adapters wrote
//! (pinned against the adapters themselves before deletion).

use relay_gate::junit::parse_bytes;
use relay_gate::python_runner::{
    duration_medians, estimate_seconds, project_junit, resolve_workers, run_rojo, run_unittest,
    select_affected, sum_budgets, RunOptions, Selection, SelectionError,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

fn write(base: &Path, rel: &str, text: &str) {
    let ruta = base.join(rel);
    if let Some(padre) = ruta.parent() {
        std::fs::create_dir_all(padre).expect("fixture dir");
    }
    std::fs::write(&ruta, text).expect("fixture file");
}

fn options(base: &Path) -> RunOptions {
    let mut opts = RunOptions {
        project_root: base.to_path_buf(),
        junit: base.join("reports/junit.xml"),
        scratch: base.join("scratch"),
        ..RunOptions::default()
    };
    if let Ok(path) = std::env::var("PATH") {
        opts.env.insert("PATH".to_string(), path);
    }
    std::fs::create_dir_all(&opts.scratch).expect("scratch");
    opts
}

fn ok_fixture(base: &Path) {
    write(base, "pyproject.toml", "[project]\nname = \"fx\"\n");
    write(base, "tests/__init__.py", "");
    write(
        base,
        "tests/test_ok.py",
        "import unittest\n\n\nclass TestOk(unittest.TestCase):\n    def test_pass(self):\n        self.assertEqual(1, 1)\n\n    @unittest.skip(\"nope\")\n    def test_skip(self):\n        pass\n",
    );
}

fn bad_fixture(base: &Path) {
    write(base, "pyproject.toml", "[project]\nname = \"fx\"\n");
    write(base, "tests/__init__.py", "");
    write(
        base,
        "tests/test_bad.py",
        "import unittest\n\n\nclass TestBad(unittest.TestCase):\n    def test_fail(self):\n        self.assertEqual(1, 2)\n\n    def test_error(self):\n        raise RuntimeError(\"boom\")\n\n    @unittest.expectedFailure\n    def test_expected(self):\n        self.assertEqual(1, 2)\n\n    @unittest.expectedFailure\n    def test_unexpected(self):\n        self.assertEqual(1, 1)\n\n    def test_sub(self):\n        for i in range(2):\n            with self.subTest(i=i):\n                self.assertEqual(i, 99)\n",
    );
}

/// Discovery (`discover -s tests`) and a green serial run: exit 0 and
/// a JUnit the gate reads back (2 cases, 1 skipped).
#[test]
fn serial_discovery_and_green_run_writes_junit() {
    let base = tempfile::tempdir().expect("tempdir");
    ok_fixture(base.path());
    let mut opts = options(base.path());
    opts.targets = vec![
        "discover".to_string(),
        "-s".to_string(),
        "tests".to_string(),
    ];
    let outcome = run_unittest(&opts).expect("serial run");
    assert_eq!(outcome.code, 0, "{}", outcome.output);
    assert_eq!(outcome.cases, 2);
    let xml = std::fs::read(&opts.junit).expect("junit");
    let (resumen, aviso, _) = parse_bytes(&xml, 0.0, &BTreeSet::new());
    assert_eq!(aviso, None);
    let resumen = resumen.expect("summary");
    assert_eq!(resumen.tests, 2);
    assert_eq!(resumen.saltados, 1);
    assert_eq!(resumen.fallos, 0);
    let filas = relay_gate::python_runner::read_cases(&opts.junit).expect("cases");
    assert_eq!(filas.len(), 2);
    assert!(filas
        .iter()
        .any(|f| f.name == "test_pass" && f.classname.ends_with("TestOk")));
    assert!(filas
        .iter()
        .any(|f| f.name == "test_skip" && f.kind.as_deref() == Some("skipped")));
}

/// Serial failure reporting: exit 1, and the same outcome mapping the
/// Python adapter wrote — failures for assertions, subtests (one case
/// each) and unexpected successes; an error for a raised exception;
/// expected failures as skipped cases.
#[test]
fn serial_failure_reporting_matches_python_counts() {
    let base = tempfile::tempdir().expect("tempdir");
    bad_fixture(base.path());
    let mut opts = options(base.path());
    opts.targets = vec![
        "discover".to_string(),
        "-s".to_string(),
        "tests".to_string(),
    ];
    let outcome = run_unittest(&opts).expect("serial run");
    assert_eq!(outcome.code, 1, "{}", outcome.output);
    assert!(outcome.output.contains("FAIL:"), "{}", outcome.output);
    let filas = relay_gate::python_runner::read_cases(&opts.junit).expect("cases");
    let por_nombre = |nombre: &str| filas.iter().find(|f| f.name == nombre);
    assert_eq!(
        por_nombre("test_fail").and_then(|f| f.kind.as_deref()),
        Some("failure")
    );
    assert_eq!(
        por_nombre("test_error").and_then(|f| f.kind.as_deref()),
        Some("error")
    );
    assert_eq!(
        por_nombre("test_expected").and_then(|f| f.kind.as_deref()),
        Some("skipped")
    );
    assert_eq!(
        por_nombre("test_unexpected").and_then(|f| f.kind.as_deref()),
        Some("failure")
    );
    assert!(por_nombre("test_sub (i=0)").is_some());
    assert!(por_nombre("test_sub (i=1)").is_some());
    let fallo = por_nombre("test_fail").expect("failure row");
    assert!(fallo.text.contains("AssertionError"), "{}", fallo.text);
    assert_eq!(fallo.classname, "test_bad.TestBad");
    let xml = std::fs::read(&opts.junit).expect("junit");
    let (resumen, _, _) = parse_bytes(&xml, 0.0, &BTreeSet::new());
    let resumen = resumen.expect("summary");
    assert_eq!(resumen.tests, 5);
    assert_eq!(resumen.fallidos, 4);
    assert_eq!(resumen.errores, 1);
    assert_eq!(resumen.saltados, 1);
}

/// An empty discovery is exit 5 with an empty JUnit (the same code
/// `python3 -m unittest` gives an empty suite).
#[test]
fn empty_suite_exits_5_with_empty_junit() {
    let base = tempfile::tempdir().expect("tempdir");
    write(base.path(), "pyproject.toml", "[project]\nname = \"fx\"\n");
    write(base.path(), "tests/__init__.py", "");
    let mut opts = options(base.path());
    opts.targets = vec![
        "discover".to_string(),
        "-s".to_string(),
        "tests".to_string(),
    ];
    let outcome = run_unittest(&opts).expect("serial run");
    assert_eq!(outcome.code, 5, "{}", outcome.output);
    assert_eq!(outcome.cases, 0);
    let xml = std::fs::read_to_string(&opts.junit).expect("junit");
    assert!(xml.contains("tests=\"0\""), "{xml}");
}

/// Parallel run: modules split over interpreters, partial JUnits
/// merged with recomputed counts, worker lines, the profile line and
/// failure traces in the adapters' format. A green parallel run over
/// the ok fixture exits 0 (same path, green data).
#[test]
fn parallel_run_merges_counts_and_prints_traces() {
    let base = tempfile::tempdir().expect("tempdir");
    ok_fixture(base.path());
    write(
        base.path(),
        "tests/test_mix.py",
        "import unittest\n\n\nclass TestMix(unittest.TestCase):\n    def test_extra_ok(self):\n        self.assertTrue(True)\n\n    def test_bad(self):\n        self.assertEqual(1, 2)\n",
    );
    let mut opts = options(base.path());
    opts.workers = "2".to_string();
    opts.targets = vec![
        "discover".to_string(),
        "-s".to_string(),
        "tests".to_string(),
    ];
    let outcome = run_unittest(&opts).expect("parallel run");
    assert_eq!(outcome.code, 1, "{}", outcome.output);
    assert_eq!(outcome.cases, 4);
    assert_eq!(outcome.failures, 1);
    assert!(
        outcome
            .output
            .contains("[paralelo] 2 intérpretes, 4 casos, 2 trabajos"),
        "{}",
        outcome.output
    );
    assert!(
        outcome
            .output
            .contains("junit unido: 4 casos, 1 fallos, 0 errores"),
        "{}",
        outcome.output
    );
    assert!(outcome.output.contains("perfil={"), "{}", outcome.output);
    assert!(
        outcome.output.contains("FAIL: test_bad (test_mix.TestMix)"),
        "{}",
        outcome.output
    );
    let xml = std::fs::read(&opts.junit).expect("junit");
    let (resumen, _, _) = parse_bytes(&xml, 0.0, &BTreeSet::new());
    let resumen = resumen.expect("summary");
    assert_eq!((resumen.tests, resumen.fallidos), (4, 1));

    // Green data over the same parallel path.
    let base2 = tempfile::tempdir().expect("tempdir");
    ok_fixture(base2.path());
    let mut opts2 = options(base2.path());
    opts2.workers = "auto".to_string();
    opts2.targets = vec![
        "discover".to_string(),
        "-s".to_string(),
        "tests".to_string(),
    ];
    let green = run_unittest(&opts2).expect("parallel green");
    assert_eq!(green.code, 0, "{}", green.output);
    assert_eq!((green.cases, green.failures, green.errors), (2, 0, 0));
}

/// A module that fails to import: the parallel path runs the broken
/// load in-process, names it `[carga-rota]` and stays red (exit 1)
/// with the error case in the JUnit.
#[test]
fn parallel_load_failure_exits_1_with_carga_rota() {
    let base = tempfile::tempdir().expect("tempdir");
    write(base.path(), "pyproject.toml", "[project]\nname = \"fx\"\n");
    write(base.path(), "tests/__init__.py", "");
    write(
        base.path(),
        "tests/test_broken.py",
        "import unittest\nimport no_existe_xyz\n\n\nclass TestBroken(unittest.TestCase):\n    def test_x(self):\n        pass\n",
    );
    let mut opts = options(base.path());
    opts.workers = "2".to_string();
    opts.targets = vec![
        "discover".to_string(),
        "-s".to_string(),
        "tests".to_string(),
    ];
    let outcome = run_unittest(&opts).expect("parallel run");
    assert_eq!(outcome.code, 1, "{}", outcome.output);
    assert!(
        outcome.output.contains("[carga-rota]"),
        "{}",
        outcome.output
    );
    let filas = relay_gate::python_runner::read_cases(&opts.junit).expect("cases");
    assert_eq!(filas.len(), 1);
    assert_eq!(filas[0].kind.as_deref(), Some("error"));
    assert!(
        filas[0].classname.contains("_FailedTest"),
        "{}",
        filas[0].classname
    );
}

/// Worker resolution: `auto` is the fixed 4, integers are themselves,
/// garbage is 1, never below 1, and a nested run collapses to 1.
#[test]
fn resolve_workers_auto_int_and_nested() {
    let vacio: BTreeMap<String, String> = BTreeMap::new();
    assert_eq!(resolve_workers("auto", &vacio), 4);
    assert_eq!(resolve_workers("3", &vacio), 3);
    assert_eq!(resolve_workers("0", &vacio), 1);
    assert_eq!(resolve_workers("garbage", &vacio), 1);
    let mut anidado = BTreeMap::new();
    anidado.insert("DW_PARALELO_ACTIVO".to_string(), "1".to_string());
    assert_eq!(resolve_workers("auto", &anidado), 1);
    let mut por_path = BTreeMap::new();
    por_path.insert(
        "PATH".to_string(),
        "/usr/bin:dw-paralelo-activo:/bin".to_string(),
    );
    assert_eq!(resolve_workers("3", &por_path), 1);
}

/// Budget merging: per-prefix sums for `unitario`/`globales`/
/// `procesos`, ` | ` join for the rest.
#[test]
fn sum_budgets_merges_worker_lines() {
    let lineas: Vec<String> = [
        "[presupuesto-unitario] 3 unitarios sobre 0.5 s: primero",
        "[presupuesto-unitario] 2 unitarios sobre 0.5 s: segundo",
        "[presupuesto-globales] 1.2 s de 2.0 s",
        "[presupuesto-globales] 0.8 s supera 3.0 s: detalle",
        "[presupuesto-procesos] top 10 tests por procesos (4)",
        "[presupuesto-procesos] top 10 tests por procesos (6): extra",
        "[presupuesto-otro] alfa",
        "[presupuesto-otro] beta",
        "linea ajena",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let salida = sum_budgets(&lineas);
    assert_eq!(
        salida,
        vec![
            "[presupuesto-globales] 2.0 s supera 3.0 s: detalle".to_string(),
            "[presupuesto-otro] alfa | beta".to_string(),
            "[presupuesto-procesos] top 10 tests por procesos (10): extra".to_string(),
            "[presupuesto-unitario] 5 unitarios sobre 0.5 s: primero, segundo".to_string(),
        ]
    );
}

/// Duration medians feed the parallel planner's estimates (module
/// prefix `module.`, class prefix `module.Class::`).
#[test]
fn duration_medians_and_estimates() {
    let history = "{\"id\": \"m.C::t1\", \"ms\": 100}\n\
                   {\"id\": \"m.C::t1\", \"ms\": 300}\n\
                   {\"id\": \"m.C::t1\", \"ms\": 200}\n\
                   not json\n\
                   {\"id\": \"m.D::t2\", \"ms\": 50}\n";
    let medianas = duration_medians(history, 5);
    assert_eq!(medianas.get("m.C::t1"), Some(&200.0));
    assert_eq!(estimate_seconds("m", None, &medianas), 0.25);
    assert_eq!(
        estimate_seconds("m", Some(&["C".to_string()]), &medianas),
        0.2
    );
}

/// Selection (`afectados`): direct importers of a changed module,
/// global locks and always-on modules are picked; unmentioned
/// non-Python changes fail closed to the full suite; a missing
/// always-on route is an error.
#[test]
fn select_affected_picks_importers_locks_and_always() {
    let mut blobs: BTreeMap<String, String> = BTreeMap::new();
    let mut add = |ruta: &str, texto: &str| {
        blobs.insert(ruta.to_string(), texto.to_string());
    };
    add("pkg/tool.py", "VALOR = 1\n");
    add("pkg/other.py", "VALOR = 2\n");
    add("tests/__init__.py", "");
    add("tests/test_tool.py", "import tool\n");
    add("tests/test_other.py", "import other\n");
    add(
        "tests/test_lock.py",
        "CANDADO_GLOBAL = True\nimport unittest\n",
    );
    add("tests/test_always.py", "import unittest\n");
    let tree_paths: Vec<String> = blobs.keys().cloned().collect();
    let siempre = vec!["tests/test_always.py".to_string()];

    let changed = vec!["pkg/tool.py".to_string()];
    let seleccion =
        select_affected(&changed, &tree_paths, &blobs, &siempre, "tests", &[]).expect("selection");
    assert_eq!(
        seleccion,
        Selection::Modules(vec![
            "test_always".to_string(),
            "test_lock".to_string(),
            "test_tool".to_string(),
        ])
    );

    let changed_cfg = vec!["config.cfg".to_string()];
    let fail_closed = select_affected(&changed_cfg, &tree_paths, &blobs, &siempre, "tests", &[])
        .expect("selection");
    assert!(
        matches!(fail_closed, Selection::FullSuite(_)),
        "{fail_closed:?}"
    );

    let falta = vec!["tests/test_missing.py".to_string()];
    let error = select_affected(&changed, &tree_paths, &blobs, &falta, "tests", &[]);
    assert_eq!(
        error,
        Err(SelectionError::MissingAlways(
            "tests/test_missing.py".to_string()
        ))
    );
}

/// `rojo`: runs the given targets with the JUnit declared in the
/// project config (serial, project root on `PYTHONPATH`).
#[test]
fn rojo_runs_targets_with_declared_junit() {
    let base = tempfile::tempdir().expect("tempdir");
    ok_fixture(base.path());
    write(
        base.path(),
        ".agent-relay/proyecto.toml",
        "junit = \"reports/junit.xml\"\n",
    );
    let mut opts = options(base.path());
    let declared = project_junit(base.path()).expect("declared junit");
    assert_eq!(declared, PathBuf::from("reports/junit.xml"));
    opts.junit = base.path().join(&declared);
    let outcome = run_rojo(&opts, &["tests/test_ok.py".to_string()]).expect("rojo");
    assert_eq!(outcome.code, 0, "{}", outcome.output);
    assert!(opts.junit.is_file());
}

/// GATE-SIN-PYTHON-AJENO: a TypeScript tree (`package.json`, no Python
/// marks) skips the runner with a motive naming the entry check: exit 0
/// with no counts (not red), no JUnit written, no suite spawned.
#[test]
fn proyecto_typescript_omite_runner_sin_correr_suite() {
    let base = tempfile::tempdir().expect("tempdir");
    write(base.path(), "package.json", "{\"name\": \"fx\"}\n");
    write(base.path(), "tests/__init__.py", "");
    write(
        base.path(),
        "tests/test_roto.py",
        "import unittest\n\n\nclass TestRoto(unittest.TestCase):\n    def test_falla(self):\n        self.assertEqual(1, 2)\n",
    );
    let mut opts = options(base.path());
    opts.targets = vec![
        "discover".to_string(),
        "-s".to_string(),
        "tests".to_string(),
    ];
    let outcome = run_unittest(&opts).expect("skip");
    assert_eq!(outcome.code, 0, "{}", outcome.output);
    assert_eq!((outcome.cases, outcome.failures, outcome.errors), (0, 0, 0));
    assert!(
        outcome.output.contains("lenguaje-marcas-del-arbol"),
        "{}",
        outcome.output
    );
    assert!(outcome.output.contains("node"), "{}", outcome.output);
    assert!(
        !opts.junit.exists(),
        "a skipped run writes no JUnit at {}",
        opts.junit.display()
    );
}

/// GATE-SIN-PYTHON-AJENO: a tree with no language marks and no declared
/// test command stays unavailable (fail-closed, no verdict), naming the
/// same entry check instead of a false red.
#[test]
fn proyecto_sin_marcas_ni_comando_queda_no_disponible() {
    let base = tempfile::tempdir().expect("tempdir");
    let mut opts = options(base.path());
    opts.targets = vec![
        "discover".to_string(),
        "-s".to_string(),
        "tests".to_string(),
    ];
    let outcome = run_unittest(&opts).expect("skip");
    assert_eq!(outcome.code, 0, "{}", outcome.output);
    assert_eq!((outcome.cases, outcome.failures, outcome.errors), (0, 0, 0));
    assert!(
        outcome.output.contains("lenguaje-marcas-del-arbol"),
        "{}",
        outcome.output
    );
    assert!(
        outcome.output.contains("no-disponible"),
        "{}",
        outcome.output
    );
    assert!(
        outcome.output.contains("sin veredicto"),
        "{}",
        outcome.output
    );
    assert!(
        !opts.junit.exists(),
        "a skipped run writes no JUnit at {}",
        opts.junit.display()
    );
}

/// GATE-SIN-PYTHON-AJENO: a Python project by marks still runs its suite
/// (no regression on the guarded path).
#[test]
fn proyecto_python_con_marcas_corre_su_suite() {
    let base = tempfile::tempdir().expect("tempdir");
    ok_fixture(base.path());
    let mut opts = options(base.path());
    opts.targets = vec![
        "discover".to_string(),
        "-s".to_string(),
        "tests".to_string(),
    ];
    let outcome = run_unittest(&opts).expect("serial run");
    assert_eq!(outcome.code, 0, "{}", outcome.output);
    assert_eq!(outcome.cases, 2);
    assert!(opts.junit.is_file());
}

/// GATE-SIN-PYTHON-AJENO: a declared test command that invokes Python
/// counts as a Python project even without tree marks.
#[test]
fn comando_declarado_python_cuenta_como_proyecto_python() {
    let base = tempfile::tempdir().expect("tempdir");
    ok_fixture(base.path());
    std::fs::remove_file(base.path().join("pyproject.toml")).expect("remove mark");
    write(
        base.path(),
        ".agent-relay/proyecto.toml",
        "gate = \"pytest tests\"\n",
    );
    let mut opts = options(base.path());
    opts.targets = vec![
        "discover".to_string(),
        "-s".to_string(),
        "tests".to_string(),
    ];
    let outcome = run_unittest(&opts).expect("serial run");
    assert_eq!(outcome.code, 0, "{}", outcome.output);
    assert_eq!(outcome.cases, 2);
}

/// GATE-SIN-PYTHON-AJENO: the gate's own `relay gate python-unittest`
/// wrapper is the runner being guarded, never evidence the project is
/// Python: a TypeScript tree with that stale default still skips.
#[test]
fn wrapper_del_runner_no_cuenta_como_comando_python() {
    let base = tempfile::tempdir().expect("tempdir");
    ok_fixture(base.path());
    std::fs::remove_file(base.path().join("pyproject.toml")).expect("remove mark");
    write(base.path(), "package.json", "{\"name\": \"fx\"}\n");
    write(
        base.path(),
        ".agent-relay/proyecto.toml",
        "gate_entrega = [\"relay gate python-unittest afectados --junit r/j.xml\"]\n",
    );
    let mut opts = options(base.path());
    opts.targets = vec![
        "discover".to_string(),
        "-s".to_string(),
        "tests".to_string(),
    ];
    let outcome = run_unittest(&opts).expect("skip");
    assert_eq!(outcome.code, 0, "{}", outcome.output);
    assert_eq!((outcome.cases, outcome.failures, outcome.errors), (0, 0, 0));
    assert!(
        outcome.output.contains("lenguaje-marcas-del-arbol"),
        "{}",
        outcome.output
    );
}
