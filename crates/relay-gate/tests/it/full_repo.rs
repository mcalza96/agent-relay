//! `full` and `tree::run` over a real temporary repo (GATE-FULL-NATIVE).
//!
//! Replaces the Python unit tests of `gate()`/`_correr_en_temporal` that drove
//! fake runs: verdict by JUnit (a zero exit with failures is red), log and
//! failures file only on red, the green cache by tree, `regate`, missing
//! `junit`/`gate`, the legacy `scripts/verificar-commit.sh`, known failures,
//! declared state and the warm tree.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::testkit::repo::{escaped_path, init, Builder, Repo};
use relay_gate::delivery::{deliver, full, FullRequest, Lote, Outcome, Request, NO_GATE, NO_JUNIT};
use relay_gate::tree::{run, Setup, State};
use relay_git::arbol::GitCli;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

const PASS: &str = r#"<testsuite tests="2" failures="0" errors="0"><testcase classname="m" name="a"/><testcase classname="m" name="b"/></testsuite>"#;
const FAIL: &str = r#"<testsuite tests="2" failures="1" errors="0"><testcase classname="m" name="a"/><testcase classname="m" name="roto"><failure message="x"/></testcase></testsuite>"#;

/// Project dir inside its own temp root (the warm tree lives next to it).
fn repo(config: &str, files: &[(&str, &str)]) -> (Repo, tempfile::TempDir, String) {
    let gestion = tempfile::tempdir().unwrap();
    let mut r = Repo::with(
        Builder::new()
            .config(config)
            .file("fx/pass.xml", PASS)
            .file("fx/fail.xml", FAIL)
            .files(files),
    )
    .unwrap();
    relay_gate::arbol_generado::escribir_vigente(r.app()).unwrap();
    let head = r.commit("vigente").unwrap();
    (r, gestion, head)
}

fn request(root: &Path, gestion: &Path, head: &str) -> FullRequest {
    FullRequest {
        project: root.join("app"),
        gestion: gestion.to_path_buf(),
        head: head.to_string(),
        stage: Some("mergear".to_string()),
        class: "mejora".to_string(),
        ..FullRequest::default()
    }
}

fn book(gestion: &Path) -> Vec<Value> {
    relay_log::gate::rows_for(gestion)
}

#[test]
fn green_counts_from_the_junit_and_leaves_no_log_nor_failures() {
    let (r, g, head) = repo(
        "gate = \"mkdir -p r && cp fx/pass.xml r/a.xml\"\njunit = \"r/a.xml\"\n",
        &[],
    );
    let report = full(&request(r.path(), g.path(), &head), &GitCli, r.path()).unwrap();
    assert_eq!(report.outcome, Outcome::Ok);
    let row = &book(g.path())[0];
    assert_eq!(row["resultado"], "ok");
    assert_eq!(row["modo"], "completa");
    assert_eq!(row["etapa"], "mergear");
    assert_eq!(row["tests"]["corridos"], 2);
    assert_eq!(row["fallos"], Value::Array(vec![]));
    assert!(row.get("log").is_none(), "a green row cites no log");
    assert_eq!(row["salida_por_hilo"], true);
}

#[test]
fn a_zero_exit_with_a_failing_junit_is_red_with_log_and_failures_file() {
    let (r, g, head) = repo(
        "gate = \"mkdir -p r && cp fx/fail.xml r/a.xml\"\njunit = \"r/a.xml\"\n",
        &[],
    );
    let report = full(&request(r.path(), g.path(), &head), &GitCli, r.path()).unwrap();
    let Outcome::Red { failures, .. } = report.outcome else {
        panic!("expected red: {:?}", report.outcome);
    };
    assert_eq!(failures, vec!["m > roto"]);
    let row = &book(g.path())[0];
    assert_eq!(row["resultado"], "rojo");
    assert!(Path::new(row["log"].as_str().unwrap()).is_file());
    let listed = std::fs::read_to_string(row["fallos_txt"].as_str().unwrap()).unwrap();
    assert_eq!(listed, "m > roto\n");
}

#[test]
fn a_green_tree_is_not_run_twice_and_regate_forces_it_with_its_reason() {
    let counter = tempfile::tempdir().unwrap();
    let runs_file = counter.path().join("runs.txt");
    let (r, g, head) = repo(
        &format!(
            "gate = \"mkdir -p r && cp fx/pass.xml r/a.xml && echo run >> {}\"\njunit = \"r/a.xml\"\n",
            escaped_path(&runs_file)
        ),
        &[],
    );
    let runs = || {
        std::fs::read_to_string(&runs_file)
            .unwrap_or_default()
            .lines()
            .count()
    };
    let req = request(r.path(), g.path(), &head);
    full(&req, &GitCli, r.path()).unwrap();
    full(&req, &GitCli, r.path()).unwrap();
    let rows = book(g.path());
    assert_eq!(
        rows[1]["resultado"], "cache",
        "the second run of a green tree is the cache"
    );
    let first = runs();
    assert_eq!(first, 1, "the cached run never ran the command");
    let regate = FullRequest {
        regate: Some("flaky".to_string()),
        ..req
    };
    full(&regate, &GitCli, r.path()).unwrap();
    let rows = book(g.path());
    assert_eq!(rows[2]["resultado"], "ok");
    assert_eq!(rows[2]["motivo"], "regate: flaky");
    assert_eq!(runs(), first + 1, "regate ran the suite again");
}

/// VERDE-SELECCION-NO-LIMPIA: a selection green after a red does not bring
/// back the full green mark, so the merge gate runs again.
#[test]
fn a_selection_green_after_a_red_does_not_restore_the_green_mark() {
    let (r, g, head) = repo(
        "gate = \"mkdir -p r && cp fx/pass.xml r/a.xml\"\njunit = \"r/a.xml\"\n",
        &[],
    );
    let req = request(r.path(), g.path(), &head);
    let report = full(&req, &GitCli, r.path()).unwrap();
    let mut red = report.row.clone();
    red.insert("resultado".into(), "rojo".into());
    red.insert("fallos".into(), vec!["m > roto"].into());
    relay_gate::delivery::record(g.path(), &red).unwrap();
    let mut selection = report.row;
    selection.insert("etapa".into(), "entrega".into());
    selection.insert("modo".into(), "incremental".into());
    selection.insert("resultado".into(), "ok-incremental".into());
    relay_gate::delivery::record(g.path(), &selection).unwrap();
    full(&req, &GitCli, r.path()).unwrap();
    assert_eq!(book(g.path())[3]["resultado"], "ok", "it ran, no cache");
}

#[test]
fn a_red_tree_runs_again() {
    let (r, g, head) = repo(
        "gate = \"mkdir -p r && cp fx/fail.xml r/a.xml\"\njunit = \"r/a.xml\"\n",
        &[],
    );
    let req = request(r.path(), g.path(), &head);
    full(&req, &GitCli, r.path()).unwrap();
    full(&req, &GitCli, r.path()).unwrap();
    let rows = book(g.path());
    assert_eq!(rows[0]["resultado"], "rojo");
    assert_eq!(rows[1]["resultado"], "rojo", "a red tree has no cache");
}

#[test]
fn without_junit_or_gate_it_is_an_error_that_records_nothing() {
    let (r, g, head) = repo("gate = \"true\"\n", &[]);
    let err = full(&request(r.path(), g.path(), &head), &GitCli, r.path())
        .unwrap_err()
        .to_string();
    assert!(err.contains(NO_JUNIT), "{err}");
    let (r, g, head) = repo("junit = \"r/a.xml\"\n", &[]);
    let err = full(&request(r.path(), g.path(), &head), &GitCli, r.path())
        .unwrap_err()
        .to_string();
    assert!(err.contains(NO_GATE), "{err}");
    assert!(book(g.path()).is_empty());
}

#[test]
fn without_gate_the_legacy_verifier_runs_in_the_checkout_with_the_sha() {
    let (r, g, head) = repo(
        "junit = \"r/a.xml\"\n",
        &[(
            "scripts/verificar-commit.sh",
            "mkdir -p r && cp fx/pass.xml r/a.xml && echo \"$1\" > seen.txt\n",
        )],
    );
    let report = full(&request(r.path(), g.path(), &head), &GitCli, r.path()).unwrap();
    assert_eq!(report.outcome, Outcome::Ok);
    let seen = std::fs::read_to_string(r.path().join("app/seen.txt")).unwrap();
    assert_eq!(seen.trim(), head);
}

#[test]
fn known_failures_do_not_count_and_a_passing_one_is_warned() {
    let (r, g, head) = repo(
        "gate = \"mkdir -p r && cp fx/fail.xml r/a.xml\"\njunit = \"r/a.xml\"\nfallos_conocidos = \"known.txt\"\n",
        &[("known.txt", "m > roto\nm > a\n")],
    );
    let report = full(&request(r.path(), g.path(), &head), &GitCli, r.path()).unwrap();
    assert_eq!(report.outcome, Outcome::Ok, "{}", report.output);
    assert!(
        report.output.contains("fallos conocidos ya pasan"),
        "{}",
        report.output
    );
}

fn setup(root: &Path, gestion: &Path, tip: &str, phase: &str, state: State) -> Setup {
    Setup {
        project: root.join("app"),
        gestion: gestion.to_path_buf(),
        tool: root.to_path_buf(),
        tip: tip.to_string(),
        phases: vec![phase.to_string()],
        junit: vec![],
        known_failures: None,
        extra: BTreeMap::new(),
        state,
        timeout_s: 60.0,
        test_max_s: 10.0,
        failures_max: 50.0,
        clean_junit: false,
        disco: Default::default(),
    }
}

fn state(dependencies: &[&str]) -> State {
    State::from_config(Some(&serde_json::json!({ "dependencias": dependencies }))).unwrap()
}

#[test]
fn target_para_el_usuario_gana_luego_el_explicito_y_el_declarado() {
    use relay_gate::tree::target_para;
    use std::path::Path;
    let tree = Path::new("/arbol");
    assert_eq!(target_para(Some("/u"), Some("/e"), Some("/d"), tree), "/u");
    assert_eq!(target_para(Some(""), Some("/e"), Some("/d"), tree), "/e");
    assert_eq!(target_para(None, Some("/e"), Some("/d"), tree), "/e");
    assert_eq!(target_para(None, None, Some("/d"), tree), "/d");
    assert_eq!(
        target_para(None, None, None, tree),
        "/arbol/target",
        "sin la clave, el target por arbol de hoy (criterio 2)"
    );
}

#[test]
fn the_gate_child_sees_the_declared_shared_target() {
    let previo = std::env::var("CARGO_TARGET_DIR").ok();
    std::env::remove_var("CARGO_TARGET_DIR");
    let (r, g, head) = repo(
        "[entorno_dev]\nCARGO_TARGET_DIR = \"/c/compartido/target\"\n",
        &[("Cargo.toml", "")],
    );
    let ran = run(
        &setup(
            r.path(),
            g.path(),
            &head,
            "echo CHILD=$CARGO_TARGET_DIR",
            state(&[]),
        ),
        &GitCli,
        true,
    )
    .unwrap();
    if let Some(v) = previo {
        std::env::set_var("CARGO_TARGET_DIR", v);
    }
    assert_eq!(ran.run.code, 0, "{}", ran.run.output);
    assert!(
        ran.run.output.contains("CHILD=/c/compartido/target"),
        "el hijo del gate ve la clave del proyecto (criterio 1): {}",
        ran.run.output
    );
}

/// The throwaway tree's own target is deleted with it, so the gate skips
/// cargo's incremental state there; a shared target and a declared value
/// keep the project's choice, and a dev run in its worktree gets no value.
#[test]
fn only_a_gate_with_a_throwaway_target_turns_incremental_off() {
    let previo = std::env::var("CARGO_TARGET_DIR").ok();
    std::env::remove_var("CARGO_TARGET_DIR");
    let shared = "[entorno_dev]\nCARGO_TARGET_DIR = \"/c/compartido/target\"\n";
    let declared = "[entorno_dev]\nCARGO_INCREMENTAL = \"declared\"\n";
    let mut seen = Vec::new();
    for config in ["", shared, declared] {
        let (r, g, head) = repo(config, &[("Cargo.toml", "")]);
        let ran = run(
            &setup(
                r.path(),
                g.path(),
                &head,
                "echo CHILD=[$CARGO_INCREMENTAL]",
                state(&[]),
            ),
            &GitCli,
            true,
        )
        .unwrap();
        assert_eq!(ran.run.code, 0, "{}", ran.run.output);
        let line = ran
            .run
            .output
            .lines()
            .find_map(|l| l.strip_prefix("CHILD="));
        seen.push(line.unwrap_or("missing").to_string());
    }
    let (r, _g, _head) = repo("", &[("Cargo.toml", "")]);
    let (_, dev) =
        relay_gate::tree::entorno_de_fases(r.path(), &std::collections::BTreeMap::new(), r.path());
    if let Some(v) = previo {
        std::env::set_var("CARGO_TARGET_DIR", v);
    }
    assert_eq!(seen, ["[0]", "[]", "[declared]"]);
    assert_eq!(dev.get("CARGO_INCREMENTAL"), None);
}

#[test]
fn the_gate_child_keeps_the_trees_own_target_without_the_key() {
    let previo = std::env::var("CARGO_TARGET_DIR").ok();
    std::env::remove_var("CARGO_TARGET_DIR");
    let (r, g, head) = repo("", &[("Cargo.toml", "")]);
    let ran = run(
        &setup(
            r.path(),
            g.path(),
            &head,
            "echo CHILD=$CARGO_TARGET_DIR",
            state(&[]),
        ),
        &GitCli,
        true,
    )
    .unwrap();
    if let Some(v) = previo {
        std::env::set_var("CARGO_TARGET_DIR", v);
    }
    assert_eq!(ran.run.code, 0, "{}", ran.run.output);
    assert!(
        ran.run.output.lines().any(|l| l
            .strip_prefix("CHILD=")
            .is_some_and(|t| t.ends_with("/target") && !t.starts_with("/c/compartido"))),
        "sin la clave, target por arbol (criterio 2): {}",
        ran.run.output
    );
}

#[test]
fn the_tree_gets_a_copy_of_the_declared_dependency_and_never_writes_back() {
    let (r, g, head) = repo("", &[(".gitignore", "vendor/\n")]);
    let p = r.path().join("app");
    std::fs::create_dir_all(p.join("vendor")).unwrap();
    std::fs::write(p.join("vendor/v.txt"), "original\n").unwrap();
    let ran = run(
        &setup(
            r.path(),
            g.path(),
            &head,
            "test -f vendor/v.txt && printf m > vendor/v.txt && cat vendor/v.txt",
            state(&["vendor"]),
        ),
        &GitCli,
        true,
    )
    .unwrap();
    assert_eq!(ran.run.code, 0, "{}", ran.run.output);
    assert!(ran.run.output.contains('m'));
    assert_eq!(
        std::fs::read_to_string(p.join("vendor/v.txt")).unwrap(),
        "original\n"
    );
}

#[test]
fn the_warm_tree_is_reused_clean_and_a_busy_slot_takes_another() {
    let (r, g, head) = repo("", &[(".gitignore", "vendor/\n")]);
    let p = r.path().join("app");
    std::fs::create_dir_all(p.join("vendor")).unwrap();
    std::fs::write(p.join("vendor/v.txt"), "v\n").unwrap();
    let pwd = |phase: &str| {
        let ran = run(
            &setup(r.path(), g.path(), &head, phase, state(&["vendor"])),
            &GitCli,
            true,
        )
        .unwrap();
        assert_eq!(ran.run.code, 0, "{}", ran.run.output);
        ran.run
            .output
            .lines()
            .find_map(|l| l.strip_prefix("PWD="))
            .unwrap()
            .to_string()
    };
    let first = pwd("printf n > nuevo.txt && echo PWD=$(pwd)");
    let second = pwd("test ! -e nuevo.txt && echo PWD=$(pwd)");
    assert_eq!(
        first, second,
        "the warm tree is reused and comes back clean"
    );
    let lock = relay_gate::tree::warm_root(&p).join("0.lock");
    let busy = std::fs::File::open(&lock).unwrap();
    busy.lock().unwrap();
    let third = pwd("echo PWD=$(pwd)");
    assert_ne!(third, first, "a busy slot takes another");
}

#[test]
fn the_row_records_the_merge_base_with_main_not_its_tip() {
    let (r, g, base) = repo(
        "gate = \"mkdir -p r && cp fx/pass.xml r/a.xml\"\njunit = \"r/a.xml\"\n",
        &[],
    );
    let p = r.path().join("app");
    r.git(&["checkout", "-q", "-b", "dev"]).unwrap();
    std::fs::write(p.join("dev.txt"), "d\n").unwrap();
    r.git(&["add", "."]).unwrap();
    r.git(&["commit", "-q", "-m", "dev"]).unwrap();
    let head = r.git(&["rev-parse", "HEAD"]).unwrap();
    r.git(&["checkout", "-q", "main"]).unwrap();
    std::fs::write(p.join("main.txt"), "m\n").unwrap();
    r.git(&["add", "."]).unwrap();
    r.git(&["commit", "-q", "-m", "main"]).unwrap();
    let main = r.git(&["rev-parse", "HEAD"]).unwrap();
    let req = FullRequest {
        gate_base: Some(main.clone()),
        ..request(r.path(), g.path(), &head)
    };
    full(&req, &GitCli, r.path()).unwrap();
    let row = &book(g.path())[0];
    assert_eq!(row["gate_base"], base.as_str());
    assert_ne!(row["gate_base"], main.as_str());
}

fn installing(key_in_project: &str) -> String {
    let (r, g, _) = repo("", &[(".gitignore", "vendor/\n"), ("lock.txt", "v2\n")]);
    let p = r.path().join("app");
    let head = r.git(&["rev-parse", "HEAD"]).unwrap();
    std::fs::create_dir_all(p.join("vendor")).unwrap();
    std::fs::write(p.join("vendor/v.txt"), "old\n").unwrap();
    std::fs::write(p.join("lock.txt"), key_in_project).unwrap();
    let state = State::from_config(Some(&serde_json::json!({
        "dependencias": ["vendor"], "clave": ["lock.txt"],
        "instalar": "printf new > vendor/v.txt"
    })))
    .unwrap();
    let ran = run(
        &setup(r.path(), g.path(), &head, "cat vendor/v.txt", state),
        &GitCli,
        true,
    )
    .unwrap();
    assert_eq!(ran.run.code, 0, "{}", ran.run.output);
    assert_eq!(
        std::fs::read_to_string(p.join("vendor/v.txt")).unwrap(),
        "old\n",
        "the install never writes back to the project"
    );
    ran.run.output
}

#[test]
fn a_lockfile_that_differs_from_the_checkout_installs_before_the_phases() {
    assert!(installing("v1\n").contains("new"));
}

#[test]
fn the_same_lockfile_keeps_the_copied_dependencies() {
    let out = installing("v2\n");
    assert!(out.contains("old") && !out.contains("new"), "{out}");
}

#[test]
fn install_must_be_a_non_empty_command() {
    for bad in [serde_json::json!(""), serde_json::json!(["npm", "ci"])] {
        assert!(State::from_config(Some(&serde_json::json!({ "instalar": bad }))).is_err());
    }
}

/// main at `lint` (the base), a `dev` branch with `dev_files`, and the merge
/// F of `dev` into main: the head a `mergear` gate runs over.
fn merge_over(
    lint: &str,
    after: &str,
    dev_files: &[(&str, &str)],
) -> (Repo, tempfile::TempDir, String) {
    merge_over_phase("sh lint.sh", lint, after, dev_files)
}

/// [`merge_over`] with its own command for the lint phase.
fn merge_over_phase(
    phase: &str,
    lint: &str,
    after: &str,
    dev_files: &[(&str, &str)],
) -> (Repo, tempfile::TempDir, String) {
    let config = &format!("gate = [\"mkdir -p r && cp fx/pass.xml r/a.xml\", \"{phase}\", \"sh after.sh\"]\njunit = \"r/a.xml\"\n");
    let (r, g, _) = repo(config, &[("lint.sh", lint), ("after.sh", after)]);
    let p = r.path().join("app");
    r.git(&["checkout", "-q", "-b", "dev"]).unwrap();
    std::fs::write(p.join("dev.txt"), "d\n").unwrap();
    for (path, text) in dev_files {
        std::fs::write(p.join(path), text).unwrap();
    }
    r.git(&["add", "."]).unwrap();
    r.git(&["commit", "-q", "-m", "dev"]).unwrap();
    r.git(&["checkout", "-q", "main"]).unwrap();
    r.git(&["merge", "-q", "--no-ff", "-m", "F", "dev"])
        .unwrap();
    let f = r.git(&["rev-parse", "HEAD"]).unwrap();
    (r, g, f)
}

#[test]
fn a_phase_main_already_fails_is_inherited_and_does_not_reject() {
    let (r, g, f) = merge_over("exit 1\n", "exit 0\n", &[]);
    let report = full(&request(r.path(), g.path(), &f), &GitCli, r.path()).unwrap();
    assert!(
        matches!(report.outcome, Outcome::Ok),
        "{:?}",
        report.outcome
    );
    let row = &book(g.path())[0];
    assert_eq!(row["resultado"], "ok");
    assert_eq!(row["fase_heredada"], "sh lint.sh");
}

#[test]
fn a_phase_the_pr_breaks_still_rejects() {
    let (r, g, f) = merge_over("exit 0\n", "exit 0\n", &[("lint.sh", "exit 1\n")]);
    let report = full(&request(r.path(), g.path(), &f), &GitCli, r.path()).unwrap();
    assert!(
        matches!(report.outcome, Outcome::Red { .. }),
        "{:?}",
        report.outcome
    );
    let row = &book(g.path())[0];
    assert_eq!(row["resultado"], "rojo");
    assert!(row.get("fase_heredada").is_none());
}

#[test]
fn after_an_inherited_phase_the_next_phases_still_judge() {
    let (r, g, f) = merge_over("exit 1\n", "exit 0\n", &[("after.sh", "exit 3\n")]);
    let report = full(&request(r.path(), g.path(), &f), &GitCli, r.path()).unwrap();
    match report.outcome {
        Outcome::Red { detail, .. } => assert!(detail.contains("sh after.sh"), "{detail}"),
        other => panic!("expected red, got {other:?}"),
    }
}

/// A base run a signal ended says nothing about main: the PR's own red is
/// not excused by it.
#[cfg(unix)]
#[test]
fn a_killed_base_run_does_not_inherit_the_red() {
    let (r, g, f) = merge_over_phase(
        ". ./lint.sh",
        "kill -9 $$\n",
        "exit 0\n",
        &[("lint.sh", "exit 1\n")],
    );
    let report = full(&request(r.path(), g.path(), &f), &GitCli, r.path()).unwrap();
    assert!(
        matches!(report.outcome, Outcome::Red { .. }),
        "{:?}",
        report.outcome
    );
}

// COLA-UNA-PUERTA: main moved outside the queue under an F that passed the
// suite; the rebuilt F runs the declared selection over `desde..F`, and a
// base the head does not contain falls back to the full suite.
#[test]
fn after_an_outside_advance_only_the_selection_since_the_green_base_runs() {
    let out = tempfile::tempdir().unwrap();
    let rango = out.path().join("rango.txt");
    let (r, g, base) = repo(
        &format!(
            "gate = \"exit 7\"\ngate_entrega = \"mkdir -p r && cp fx/pass.xml r/a.xml && echo $GATE_BASE..$GATE_HEAD > {}\"\njunit = \"r/a.xml\"\n",
            escaped_path(&rango)
        ),
        &[],
    );
    let p = r.path().join("app");
    std::fs::write(p.join("otro"), "x").unwrap();
    r.git(&["add", "otro"]).unwrap();
    r.git(&["commit", "-q", "-m", "outside advance"]).unwrap();
    let head = r.git(&["rev-parse", "HEAD"]).unwrap();
    let req = FullRequest {
        seleccion_desde: Some(base.clone()),
        ..request(r.path(), g.path(), &head)
    };
    let report = full(&req, &GitCli, r.path()).unwrap();
    assert_eq!(report.outcome, Outcome::Ok, "the suite (exit 7) never ran");
    let row = &book(g.path())[0];
    assert_eq!(row["resultado"], "ok-incremental");
    assert_eq!(row["modo"], "incremental");
    assert_eq!(row["desde_verde"], base.as_str());
    assert_eq!(
        std::fs::read_to_string(&rango).unwrap().trim(),
        format!("{base}..{head}")
    );
    let ajena = FullRequest {
        seleccion_desde: Some(head.clone()),
        ..request(r.path(), g.path(), &base)
    };
    let report = full(&ajena, &GitCli, r.path()).unwrap();
    assert_ne!(
        report.outcome,
        Outcome::Ok,
        "a base the head lacks runs the suite"
    );
    assert_eq!(book(g.path())[1]["modo"], "completa");
}

// GATE-FASES-POR-DIFF: the full branch exports the resolved base and the
// tip to its phases, so a phase guard can diff what it must judge even
// when no selection ran.
#[test]
fn a_full_gate_without_selection_exports_gate_base_and_head() {
    let out = tempfile::tempdir().unwrap();
    let rango = out.path().join("rango.txt");
    let (r, g, base) = repo(
        &format!(
            "gate = \"mkdir -p r && cp fx/pass.xml r/a.xml && echo $GATE_BASE..$GATE_HEAD > {}\"\njunit = \"r/a.xml\"\n",
            escaped_path(&rango)
        ),
        &[],
    );
    let p = r.path().join("app");
    std::fs::write(p.join("otro"), "x").unwrap();
    r.git(&["add", "otro"]).unwrap();
    r.git(&["commit", "-q", "-m", "head over base"]).unwrap();
    let head = r.git(&["rev-parse", "HEAD"]).unwrap();
    let req = FullRequest {
        gate_base: Some(base.clone()),
        ..request(r.path(), g.path(), &head)
    };
    let report = full(&req, &GitCli, r.path()).unwrap();
    assert_eq!(report.outcome, Outcome::Ok);
    assert_eq!(
        std::fs::read_to_string(&rango).unwrap().trim(),
        format!("{base}..{head}")
    );
}

// GATE-FASES-POR-DIFF round 2: a gate_base resolved to the tip itself
// (the inherited-red rerun of the base tree, heredado.rs) must not export
// the pair: an empty base..tip diff would let every guarded phase skip
// and read the base tree as a complete green. With both absent the
// guards fail closed and run, as they did before the pair existed.
#[cfg(unix)]
#[test]
fn a_full_gate_with_gate_base_equal_to_head_leaves_guards_to_run() {
    let out = tempfile::tempdir().unwrap();
    let runs = out.path().join("guardas.txt");
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/gate-fases.sh");
    let (r, g, head) = repo(
        &format!(
            "gate = \"mkdir -p r && cp fx/pass.xml r/a.xml && if bash {} clippy; then echo clippy >> {}; fi && if bash {} windows; then echo windows >> {}; fi\"\njunit = \"r/a.xml\"\n",
            script.display(),
            runs.display(),
            script.display(),
            runs.display(),
        ),
        &[],
    );
    let req = FullRequest {
        gate_base: Some(head.clone()),
        ..request(r.path(), g.path(), &head)
    };
    let report = full(&req, &GitCli, r.path()).unwrap();
    assert_eq!(report.outcome, Outcome::Ok);
    assert_eq!(
        std::fs::read_to_string(&runs).unwrap(),
        "clippy\nwindows\n",
        "both guards fail closed when gate_base resolves to the tip"
    );
}

#[cfg(unix)] // the guard is the bash script the POSIX merge gate runs
fn gate_phase_runs(app: &Path, phase: &str, base: Option<&str>, head: &str) -> bool {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/gate-fases.sh");
    let mut cmd = std::process::Command::new("bash");
    cmd.arg(&script)
        .arg(phase)
        .current_dir(app)
        .env("GATE_HEAD", head);
    match base {
        Some(base) => {
            cmd.env("GATE_BASE", base);
        }
        None => {
            cmd.env_remove("GATE_BASE");
        }
    }
    cmd.status().unwrap().success()
}

// GATE-FASES-POR-DIFF: docs-only diff skips both phases, a plain `.rs`
// runs clippy only, a platform-marked `.rs` and a manifest change run
// both, and a missing GATE_BASE fails closed to both.
#[cfg(unix)]
#[test]
fn gate_phases_script_skips_only_what_the_diff_cannot_change() {
    let (mut r, _g, base) = repo("junit = \"r/a.xml\"\n", &[]);
    let app = r.app().to_path_buf();

    r.write("docs.md", "x").unwrap();
    let head = r.commit("docs only").unwrap();
    assert!(!gate_phase_runs(&app, "clippy", Some(&base), &head));
    assert!(!gate_phase_runs(&app, "windows", Some(&base), &head));

    let prev = head;
    r.write("crates/demo/lib.rs", "pub fn x() {}\n").unwrap();
    let head = r.commit("plain rs").unwrap();
    assert!(gate_phase_runs(&app, "clippy", Some(&prev), &head));
    assert!(!gate_phase_runs(&app, "windows", Some(&prev), &head));

    let prev = head;
    r.write("crates/demo/lib.rs", "#[cfg(unix)]\npub fn x() {}\n")
        .unwrap();
    let head = r.commit("marked rs").unwrap();
    assert!(gate_phase_runs(&app, "clippy", Some(&prev), &head));
    assert!(gate_phase_runs(&app, "windows", Some(&prev), &head));

    // A large marked `.rs` whose marker sits on line 1 must still run
    // windows: `git grep` without a pipe cannot die of SIGPIPE there.
    let prev = head;
    let mut grande = String::from("#[cfg(unix)]\npub fn g() {}\n");
    grande.push_str(&"// padding\n".repeat(20_000));
    assert!(grande.len() > 200 * 1024);
    r.write("crates/demo/lib.rs", &grande).unwrap();
    let head = r.commit("large marked rs").unwrap();
    assert!(gate_phase_runs(&app, "clippy", Some(&prev), &head));
    assert!(gate_phase_runs(&app, "windows", Some(&prev), &head));

    let prev = head;
    r.write(
        "crates/demo/lib.rs",
        "#[cfg(not(windows))]\npub fn n() {}\n",
    )
    .unwrap();
    let head = r.commit("cfg not windows rs").unwrap();
    assert!(gate_phase_runs(&app, "clippy", Some(&prev), &head));
    assert!(gate_phase_runs(&app, "windows", Some(&prev), &head));

    let prev = head;
    r.write("crates/demo/lib.rs", "pub const W: bool = cfg!(windows);\n")
        .unwrap();
    let head = r.commit("cfg bang windows rs").unwrap();
    assert!(gate_phase_runs(&app, "clippy", Some(&prev), &head));
    assert!(gate_phase_runs(&app, "windows", Some(&prev), &head));

    let prev = head;
    r.write("crates/demo/lib.rs", "pub const U: bool = cfg!(unix);\n")
        .unwrap();
    let head = r.commit("cfg bang unix rs").unwrap();
    assert!(gate_phase_runs(&app, "clippy", Some(&prev), &head));
    assert!(gate_phase_runs(&app, "windows", Some(&prev), &head));

    let prev = head;
    r.write(
        "crates/demo/lib.rs",
        "#[cfg(not(any(unix, windows)))]\npub fn n() {}\n",
    )
    .unwrap();
    let head = r.commit("cfg not any unix windows rs").unwrap();
    assert!(gate_phase_runs(&app, "clippy", Some(&prev), &head));
    assert!(gate_phase_runs(&app, "windows", Some(&prev), &head));

    let prev = head;
    r.write("Cargo.lock", "version = 4\n").unwrap();
    let head = r.commit("lockfile").unwrap();
    assert!(gate_phase_runs(&app, "clippy", Some(&prev), &head));
    assert!(gate_phase_runs(&app, "windows", Some(&prev), &head));

    assert!(gate_phase_runs(&app, "clippy", None, &head));
    assert!(gate_phase_runs(&app, "windows", None, &head));
}

/// One unit of the selection tests: a crate manifest (with `deps` as
/// dev-dependencies) and an empty library.
fn unidad(nombre: &str, deps: &[&str]) -> Vec<(String, String)> {
    let mut toml = format!("[package]\nname = \"{nombre}\"\n[dev-dependencies]\n");
    for dep in deps {
        toml.push_str(&format!("{dep} = {{ path = \"../{dep}\" }}\n"));
    }
    vec![
        (format!("crates/{nombre}/Cargo.toml"), toml),
        (format!("crates/{nombre}/src/lib.rs"), String::new()),
    ]
}

/// A repo whose project declares the units, at its base commit.
fn repo_con_unidades(config: &str, units: &[(&str, &[&str])]) -> (Repo, tempfile::TempDir, String) {
    let mut archivos: Vec<(String, String)> = Vec::new();
    for (nombre, deps) in units {
        archivos.extend(unidad(nombre, deps));
    }
    let refs: Vec<(&str, &str)> = archivos
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    repo(config, &refs)
}

/// Selection config for the tests below: the full `gate` writes its pass
/// JUnit and leaves a sentinel in `runs`; the delivery selection copies
/// the same JUnit and echoes the selectors it got.
fn config_con_seleccion(runs: &Path, arbol: Option<&str>, fusion: Option<&str>) -> String {
    let arbol_linea = arbol
        .map(|a| format!("tests_arbol = [\"{a}\"]\n"))
        .unwrap_or_default();
    let fusion_linea = fusion
        .map(|f| format!("gate_fusion = [\"{f}\"]\n"))
        .unwrap_or_default();
    format!(
        "gate = \"mkdir -p r && cp fx/pass.xml r/a.xml && echo suite >> {runs}\"\n\
         gate_entrega = [\"mkdir -p r && cp fx/pass.xml r/a.xml\", \"echo SEL={{seleccion}}\"]\n\
         {fusion_linea}\
         {arbol_linea}\
         junit = \"r/a.xml\"\n\
         [seleccion]\n\
         unidades = \"crates\"\n\
         grafo = \"cargo\"\n\
         por_unidad = \"-p {{unidad}}\"\n\
         todas = \"--workspace\"\n\
         amplia = 0.8\n",
        runs = escaped_path(runs),
    )
}

fn tocar(r: &Repo, path: &str, text: &str) {
    std::fs::write(r.path().join("app").join(path), text).unwrap();
}

fn fusionar(r: &Repo, branch: &str) -> String {
    r.git(&["checkout", "-q", "main"]).unwrap();
    r.git(&["merge", "-q", "--no-ff", "-m", "F", branch])
        .unwrap();
    r.git(&["rev-parse", "HEAD"]).unwrap()
}

/// PATH is process-wide: the tests that put a fake tool on PATH (the fake
/// `cargo` of the selection-over-F test and the fake `gh` below) serialize
/// on this lock so neither one's restore clobbers the other's PATH.
static PATH_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// A fake `cargo` on PATH: every call echoes its arguments and exits 0,
/// so a declared tree-test phase (`cargo nextest run ...`) runs without a
/// real build. One test on purpose, like the fake `gh` below: PATH is
/// process-wide and the scenarios must not race each other.
#[cfg(unix)]
fn cargo_falso(bin: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(bin).unwrap();
    let cargo = bin.join("cargo");
    std::fs::write(&cargo, "#!/bin/sh\necho \"CARGO-FALSO $*\"\nexit 0\n").unwrap();
    let mut permisos = std::fs::metadata(&cargo).unwrap().permissions();
    permisos.set_mode(0o755);
    std::fs::set_permissions(&cargo, permisos).unwrap();
}

// No green base: the merge gate runs the selection over F (first
// parent..F) — the touched crate plus its dependents, with the tree
// tests first — and never the full suite; a `complete_suite` request
// over the same F still runs the whole declared suite.
#[cfg(unix)]
#[test]
fn without_a_green_base_the_merge_runs_the_selection_over_f_with_dependents_and_tree_tests() {
    let out = tempfile::tempdir().unwrap();
    let runs = out.path().join("suite.txt");
    let config = config_con_seleccion(runs.as_path(), Some("-p hoja --test it"), None);
    let (r, g, base) = repo_con_unidades(
        &config,
        &[
            ("nucleo", &[][..]),
            ("motor", &["nucleo"][..]),
            ("hoja", &[][..]),
            ("otra", &[][..]),
        ],
    );
    r.git(&["checkout", "-q", "-b", "dev"]).unwrap();
    tocar(&r, "crates/nucleo/src/lib.rs", "// x\n");
    r.git(&["add", "."]).unwrap();
    r.git(&["commit", "-q", "-m", "dev"]).unwrap();
    let f = fusionar(&r, "dev");
    assert_eq!(r.git(&["rev-parse", "HEAD^1"]).unwrap(), base);
    let bin = out.path().join("bin");
    cargo_falso(&bin);
    let _path_guard = PATH_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let viejo = std::env::var("PATH").ok();
    let mut rutas = vec![bin.to_path_buf()];
    if let Some(v) = &viejo {
        rutas.extend(std::env::split_paths(v));
    }
    std::env::set_var("PATH", std::env::join_paths(rutas).unwrap_or_default());
    let corrida = full(&request(r.path(), g.path(), &f), &GitCli, r.path());
    match &viejo {
        Some(v) => std::env::set_var("PATH", v),
        None => std::env::remove_var("PATH"),
    }
    let report = corrida.unwrap();
    assert_eq!(report.outcome, Outcome::Ok);
    assert!(
        std::fs::read_to_string(&runs)
            .unwrap_or_default()
            .is_empty(),
        "the full suite never ran"
    );
    let row = &book(g.path())[0];
    assert_eq!(row["resultado"], "ok-incremental");
    assert_eq!(row["modo"], "incremental");
    assert_eq!(row["seleccion_desde"], base.as_str());
    assert!(row.get("desde_verde").is_none(), "no green base");
    assert_eq!(
        row["motivo"],
        format!("selección sobre F {}..F", &base[..12])
    );
    assert!(
        report.output.contains("SEL=-p motor -p nucleo"),
        "touched crate plus its dependent: {}",
        report.output
    );
    let arbol = report
        .output
        .find("CARGO-FALSO nextest run --profile ci -p hoja --test it")
        .expect("the tree-test phase ran");
    let sel = report.output.find("SEL=").expect("the selection ran");
    assert!(arbol < sel, "the tree tests go first");
    let completa = FullRequest {
        complete_suite: true,
        ..request(r.path(), g.path(), &f)
    };
    let report = full(&completa, &GitCli, r.path()).unwrap();
    assert_eq!(report.outcome, Outcome::Ok);
    let rows = book(g.path());
    assert_eq!(rows[1]["modo"], "completa");
    assert_eq!(
        std::fs::read_to_string(&runs).unwrap().trim(),
        "suite",
        "a complete_suite request runs the whole suite"
    );
}

// The seed is over F, never only the PR: F also carries a main-side
// change to `nucleo`, so its dependent `motor` enters the selection even
// though the PR's own change touches only `hoja`.
#[test]
fn a_main_side_change_carried_by_f_selects_its_dependents() {
    let out = tempfile::tempdir().unwrap();
    let runs = out.path().join("suite.txt");
    let config = config_con_seleccion(runs.as_path(), None, None);
    let (r, g, _base) = repo_con_unidades(
        &config,
        &[
            ("nucleo", &[][..]),
            ("motor", &["nucleo"][..]),
            ("hoja", &[][..]),
            ("otra", &[][..]),
        ],
    );
    r.git(&["checkout", "-q", "-b", "avance"]).unwrap();
    tocar(&r, "crates/nucleo/src/lib.rs", "// main\n");
    r.git(&["add", "."]).unwrap();
    r.git(&["commit", "-q", "-m", "main-side change"]).unwrap();
    tocar(&r, "crates/hoja/src/lib.rs", "// pr\n");
    r.git(&["add", "."]).unwrap();
    r.git(&["commit", "-q", "-m", "pr change"]).unwrap();
    let f = fusionar(&r, "avance");
    let report = full(&request(r.path(), g.path(), &f), &GitCli, r.path()).unwrap();
    assert_eq!(report.outcome, Outcome::Ok);
    assert!(
        std::fs::read_to_string(&runs)
            .unwrap_or_default()
            .is_empty(),
        "the full suite never ran"
    );
    let row = &book(g.path())[0];
    assert_eq!(row["modo"], "incremental");
    assert!(
        report.output.contains("SEL=-p hoja -p motor -p nucleo"),
        "the dependent of the main-side change enters: {}",
        report.output
    );
}

// A batch F2 = (main + PR1) + PR2: the selection starts at the main of the
// batch, so the crate only PR1 touches is tested too. An origin that does
// not read runs the complete suite, never the last PR's selection.
#[test]
fn a_batch_selects_what_every_pr_changes_and_an_unreadable_origin_runs_everything() {
    let out = tempfile::tempdir().unwrap();
    let runs = out.path().join("suite.txt");
    let config = config_con_seleccion(runs.as_path(), None, None);
    let (r, g, origen) = repo_con_unidades(
        &config,
        &[
            ("nucleo", &[][..]),
            ("motor", &["nucleo"][..]),
            ("hoja", &[][..]),
            ("otra", &[][..]),
        ],
    );
    let mut fusiones = Vec::new();
    for (branch, unit) in [("pr1", "nucleo"), ("pr2", "hoja")] {
        r.git(&["checkout", "-q", "-b", branch, &origen]).unwrap();
        tocar(&r, &format!("crates/{unit}/src/lib.rs"), "// x\n");
        r.git(&["add", "."]).unwrap();
        r.git(&["commit", "-q", "-m", branch]).unwrap();
        fusiones.push(fusionar(&r, branch));
    }
    let lote = |origen: &str| FullRequest {
        gate_base: Some(fusiones[0].clone()),
        lote: Some(Lote {
            origen: origen.to_string(),
            ..Lote::default()
        }),
        ..request(r.path(), g.path(), &fusiones[1])
    };
    let report = full(&lote(&origen), &GitCli, r.path()).unwrap();
    assert_eq!(report.outcome, Outcome::Ok);
    assert!(
        report.output.contains("SEL=-p hoja -p motor -p nucleo"),
        "both PRs of the batch are selected: {}",
        report.output
    );
    let row = &book(g.path())[0];
    assert_eq!(row["seleccion_desde"], origen.as_str());
    assert_eq!(row["gate_base"], fusiones[0].as_str(), "the base stays");
    assert!(!runs.exists(), "the full suite never ran");

    let ilegible = "0123456789abcdef0123456789abcdef01234567";
    let report = full(&lote(ilegible), &GitCli, r.path()).unwrap();
    assert_eq!(report.outcome, Outcome::Ok);
    assert_eq!(book(g.path())[1]["modo"], "completa");
    assert_eq!(std::fs::read_to_string(&runs).unwrap().trim(), "suite");
}

// A head with no readable first parent (a plain commit, not a merge F)
// cannot seed a selection: the complete suite runs.
#[test]
fn an_unreadable_base_runs_the_complete_suite() {
    let out = tempfile::tempdir().unwrap();
    let runs = out.path().join("suite.txt");
    let config = config_con_seleccion(runs.as_path(), None, None);
    let (mut r, g, _base) = repo_con_unidades(
        &config,
        &[
            ("nucleo", &[][..]),
            ("motor", &["nucleo"][..]),
            ("hoja", &[][..]),
        ],
    );
    r.write("crates/nucleo/src/lib.rs", "// x\n").unwrap();
    let head = r.commit("plain").unwrap();
    let report = full(&request(r.path(), g.path(), &head), &GitCli, r.path()).unwrap();
    assert_eq!(report.outcome, Outcome::Ok);
    let row = &book(g.path())[0];
    assert_eq!(row["modo"], "completa");
    assert!(
        !report.output.contains("SEL="),
        "the selection never ran: {}",
        report.output
    );
    assert_eq!(std::fs::read_to_string(&runs).unwrap().trim(), "suite");
}

// A change reaching the declared `amplia` share (9 of 10 units) is not a
// selection: the complete suite runs over F.
#[test]
fn a_broad_selection_over_f_runs_the_complete_suite() {
    let out = tempfile::tempdir().unwrap();
    let runs = out.path().join("suite.txt");
    let config = config_con_seleccion(runs.as_path(), None, None);
    let nombres: Vec<String> = (0..10).map(|i| format!("u{i}")).collect();
    let units: Vec<(&str, &[&str])> = nombres.iter().map(|n| (n.as_str(), &[][..])).collect();
    let (r, g, _base) = repo_con_unidades(&config, &units);
    r.git(&["checkout", "-q", "-b", "dev"]).unwrap();
    for n in &nombres[..9] {
        tocar(&r, &format!("crates/{n}/src/lib.rs"), "// x\n");
    }
    r.git(&["add", "."]).unwrap();
    r.git(&["commit", "-q", "-m", "dev"]).unwrap();
    let f = fusionar(&r, "dev");
    let report = full(&request(r.path(), g.path(), &f), &GitCli, r.path()).unwrap();
    assert_eq!(report.outcome, Outcome::Ok);
    let row = &book(g.path())[0];
    assert_eq!(row["modo"], "completa");
    assert!(
        !report.output.contains("SEL="),
        "the broad selection never ran: {}",
        report.output
    );
    assert_eq!(std::fs::read_to_string(&runs).unwrap().trim(), "suite");
}

// Without a declared `gate_entrega` there is no selection to run over F:
// the complete suite decides, as today.
#[test]
fn without_gate_entrega_the_merge_runs_the_complete_suite() {
    let out = tempfile::tempdir().unwrap();
    let runs = out.path().join("suite.txt");
    let config = format!(
        "gate = \"mkdir -p r && cp fx/pass.xml r/a.xml && echo suite >> {runs}\"\n\
         junit = \"r/a.xml\"\n\
         [seleccion]\n\
         unidades = \"crates\"\n\
         grafo = \"cargo\"\n\
         por_unidad = \"-p {{unidad}}\"\n\
         todas = \"--workspace\"\n\
         amplia = 0.8\n",
        runs = escaped_path(&runs),
    );
    let (r, g, _base) = repo_con_unidades(
        &config,
        &[
            ("nucleo", &[][..]),
            ("motor", &["nucleo"][..]),
            ("hoja", &[][..]),
        ],
    );
    r.git(&["checkout", "-q", "-b", "dev"]).unwrap();
    tocar(&r, "crates/nucleo/src/lib.rs", "// x\n");
    r.git(&["add", "."]).unwrap();
    r.git(&["commit", "-q", "-m", "dev"]).unwrap();
    let f = fusionar(&r, "dev");
    let report = full(&request(r.path(), g.path(), &f), &GitCli, r.path()).unwrap();
    assert_eq!(report.outcome, Outcome::Ok);
    let row = &book(g.path())[0];
    assert_eq!(row["modo"], "completa");
    assert_eq!(row["sin"], serde_json::json!(["afectados"]));
    assert_eq!(std::fs::read_to_string(&runs).unwrap().trim(), "suite");
}

// MERGE-SELECCION-WINDOWS: a selection that replaces the full suite over
// the merge (green-base or over-F path) runs the declared `gate_fusion`
// phases last; a red one rejects; the full suite and delivery never run
// them; without the key the selection phases are today's.
#[test]
fn after_an_outside_advance_the_selection_runs_gate_fusion_last() {
    let out = tempfile::tempdir().unwrap();
    let orden = out.path().join("orden.txt");
    let (r, g, base) = repo(
        &format!(
            "gate = \"exit 7\"\ngate_entrega = \"mkdir -p r && cp fx/pass.xml r/a.xml && echo sel >> {orden}\"\ngate_fusion = [\"echo fusion >> {orden}\"]\njunit = \"r/a.xml\"\n",
            orden = escaped_path(&orden)
        ),
        &[],
    );
    let p = r.path().join("app");
    std::fs::write(p.join("otro"), "x").unwrap();
    r.git(&["add", "otro"]).unwrap();
    r.git(&["commit", "-q", "-m", "outside advance"]).unwrap();
    let head = r.git(&["rev-parse", "HEAD"]).unwrap();
    let req = FullRequest {
        seleccion_desde: Some(base.clone()),
        ..request(r.path(), g.path(), &head)
    };
    let report = full(&req, &GitCli, r.path()).unwrap();
    assert_eq!(report.outcome, Outcome::Ok, "the suite (exit 7) never ran");
    let row = &book(g.path())[0];
    assert_eq!(row["modo"], "incremental");
    assert_eq!(
        std::fs::read_to_string(&orden).unwrap(),
        "sel\nfusion\n",
        "the fusion phase runs after the selection phases"
    );
}

#[test]
fn a_red_gate_fusion_phase_rejects_a_selection_since_the_green_base() {
    let (r, g, base) = repo(
        "gate = \"exit 7\"\ngate_entrega = \"mkdir -p r && cp fx/pass.xml r/a.xml\"\ngate_fusion = [\"if [ -f malo.txt ]; then echo fusion-roja; exit 1; fi\"]\njunit = \"r/a.xml\"\n",
        &[],
    );
    let p = r.path().join("app");
    std::fs::write(p.join("malo.txt"), "x").unwrap();
    r.git(&["add", "malo.txt"]).unwrap();
    r.git(&["commit", "-q", "-m", "outside advance"]).unwrap();
    let head = r.git(&["rev-parse", "HEAD"]).unwrap();
    let req = FullRequest {
        seleccion_desde: Some(base),
        ..request(r.path(), g.path(), &head)
    };
    let report = full(&req, &GitCli, r.path()).unwrap();
    assert!(
        matches!(report.outcome, Outcome::Red { .. }),
        "a red fusion phase rejects: {:?} {}",
        report.outcome,
        report.output
    );
    assert!(report.output.contains("fusion-roja"), "{}", report.output);
}

#[test]
fn without_gate_fusion_a_selection_since_runs_only_its_declared_phases() {
    let out = tempfile::tempdir().unwrap();
    let orden = out.path().join("orden.txt");
    let (r, g, base) = repo(
        &format!(
            "gate = \"exit 7\"\ngate_entrega = \"mkdir -p r && cp fx/pass.xml r/a.xml && echo sel >> {orden}\"\njunit = \"r/a.xml\"\n",
            orden = escaped_path(&orden)
        ),
        &[],
    );
    let p = r.path().join("app");
    std::fs::write(p.join("otro"), "x").unwrap();
    r.git(&["add", "otro"]).unwrap();
    r.git(&["commit", "-q", "-m", "outside advance"]).unwrap();
    let head = r.git(&["rev-parse", "HEAD"]).unwrap();
    let req = FullRequest {
        seleccion_desde: Some(base),
        ..request(r.path(), g.path(), &head)
    };
    let report = full(&req, &GitCli, r.path()).unwrap();
    assert_eq!(report.outcome, Outcome::Ok, "the suite (exit 7) never ran");
    assert_eq!(book(g.path())[0]["modo"], "incremental");
    assert_eq!(std::fs::read_to_string(&orden).unwrap(), "sel\n");
}

#[test]
fn without_a_green_base_the_merge_selection_over_f_runs_gate_fusion() {
    let out = tempfile::tempdir().unwrap();
    let runs = out.path().join("suite.txt");
    let extra = out.path().join("extra.txt");
    let fusion = format!("echo extra >> {}", escaped_path(&extra));
    let config = config_con_seleccion(runs.as_path(), None, Some(&fusion));
    let (r, g, base) = repo_con_unidades(
        &config,
        &[
            ("nucleo", &[][..]),
            ("motor", &["nucleo"][..]),
            ("hoja", &[][..]),
            ("otra", &[][..]),
        ],
    );
    r.git(&["checkout", "-q", "-b", "dev"]).unwrap();
    tocar(&r, "crates/nucleo/src/lib.rs", "// x\n");
    r.git(&["add", "."]).unwrap();
    r.git(&["commit", "-q", "-m", "dev"]).unwrap();
    let f = fusionar(&r, "dev");
    let report = full(&request(r.path(), g.path(), &f), &GitCli, r.path()).unwrap();
    assert_eq!(report.outcome, Outcome::Ok, "{}", report.output);
    let row = &book(g.path())[0];
    assert_eq!(row["modo"], "incremental");
    assert_eq!(row["seleccion_desde"], base.as_str());
    assert!(
        std::fs::read_to_string(&runs)
            .unwrap_or_default()
            .is_empty(),
        "the full suite never ran"
    );
    assert_eq!(
        std::fs::read_to_string(&extra).unwrap(),
        "extra\n",
        "the fusion phase ran once"
    );
}

#[test]
fn a_red_gate_fusion_phase_rejects_the_selection_over_f() {
    let out = tempfile::tempdir().unwrap();
    let runs = out.path().join("suite.txt");
    let config = config_con_seleccion(
        runs.as_path(),
        None,
        Some("if [ -f malo.txt ]; then echo fusion-roja; exit 1; fi"),
    );
    let (r, g, _base) = repo_con_unidades(
        &config,
        &[
            ("nucleo", &[][..]),
            ("motor", &["nucleo"][..]),
            ("hoja", &[][..]),
            ("otra", &[][..]),
        ],
    );
    r.git(&["checkout", "-q", "-b", "dev"]).unwrap();
    tocar(&r, "crates/nucleo/src/lib.rs", "// x\n");
    std::fs::write(r.path().join("app/malo.txt"), "x").unwrap();
    r.git(&["add", "."]).unwrap();
    r.git(&["commit", "-q", "-m", "dev"]).unwrap();
    let f = fusionar(&r, "dev");
    let report = full(&request(r.path(), g.path(), &f), &GitCli, r.path()).unwrap();
    assert!(
        matches!(report.outcome, Outcome::Red { .. }),
        "a red fusion phase rejects: {:?} {}",
        report.outcome,
        report.output
    );
    assert!(report.output.contains("fusion-roja"), "{}", report.output);
    assert!(
        std::fs::read_to_string(&runs)
            .unwrap_or_default()
            .is_empty(),
        "the full suite never ran"
    );
}

#[test]
fn a_complete_suite_request_does_not_run_gate_fusion() {
    let out = tempfile::tempdir().unwrap();
    let runs = out.path().join("suite.txt");
    let extra = out.path().join("extra.txt");
    let fusion = format!("echo extra >> {}", escaped_path(&extra));
    let config = config_con_seleccion(runs.as_path(), None, Some(&fusion));
    let (r, g, _base) = repo_con_unidades(
        &config,
        &[
            ("nucleo", &[][..]),
            ("motor", &["nucleo"][..]),
            ("hoja", &[][..]),
            ("otra", &[][..]),
        ],
    );
    r.git(&["checkout", "-q", "-b", "dev"]).unwrap();
    tocar(&r, "crates/nucleo/src/lib.rs", "// x\n");
    r.git(&["add", "."]).unwrap();
    r.git(&["commit", "-q", "-m", "dev"]).unwrap();
    let f = fusionar(&r, "dev");
    let req = FullRequest {
        complete_suite: true,
        ..request(r.path(), g.path(), &f)
    };
    let report = full(&req, &GitCli, r.path()).unwrap();
    assert_eq!(report.outcome, Outcome::Ok, "{}", report.output);
    assert_eq!(book(g.path())[0]["modo"], "completa");
    assert_eq!(
        std::fs::read_to_string(&runs).unwrap().trim(),
        "suite",
        "the full suite ran"
    );
    assert!(
        std::fs::read_to_string(&extra)
            .unwrap_or_default()
            .is_empty(),
        "gate_fusion never runs alongside the full suite"
    );
}

#[test]
fn delivery_never_runs_gate_fusion() {
    let out = tempfile::tempdir().unwrap();
    let extra = out.path().join("extra.txt");
    let (r, g, head) = repo(
        &format!(
            "gate_entrega = \"mkdir -p r && cp fx/pass.xml r/a.xml\"\ngate_fusion = [\"echo extra >> {extra}\"]\njunit = \"r/a.xml\"\n",
            extra = escaped_path(&extra)
        ),
        &[],
    );
    let req = Request {
        project: r.path().join("app"),
        gestion: g.path().to_path_buf(),
        head: head.clone(),
        class: "mejora".to_string(),
        sha_dev: Some(head),
        ..Request::default()
    };
    let report = deliver(&req, &GitCli, r.path()).unwrap();
    assert_eq!(report.outcome, Outcome::Ok, "{}", report.output);
    assert!(
        std::fs::read_to_string(&extra)
            .unwrap_or_default()
            .is_empty(),
        "delivery never runs a fusion phase"
    );
}

/// A dependency is never a link into the project (costos 2026-12-14: a
/// linked `node_modules` let the tree's install write into the checkout and
/// a `node_modules/node_modules` self-link broke every gate build). A link
/// left by an older version is replaced by a clone.
#[cfg(unix)] // needs a real symlink to be stale; Windows `enlazar` copies
#[test]
fn a_linked_dependency_is_replaced_by_a_clone_never_kept() {
    use relay_gate::tree::clone_state;
    let base = tempfile::tempdir().unwrap();
    let project = base.path().join("app");
    let tree = base.path().join("tree");
    std::fs::create_dir_all(project.join("deps/pkg")).unwrap();
    std::fs::write(project.join("deps/pkg/x.js"), "x").unwrap();
    std::fs::create_dir_all(&tree).unwrap();
    init(&tree).unwrap();
    std::fs::write(tree.join(".gitignore"), "deps/\n").unwrap();
    std::os::unix::fs::symlink(project.join("deps"), tree.join("deps")).unwrap();
    clone_state(&project, &tree, &state(&["deps"]));
    assert!(!tree.join("deps").is_symlink(), "the stale link is gone");
    assert!(tree.join("deps/pkg/x.js").is_file(), "cloned, not linked");
}

/// DEPENDENCIAS-REUSO-DEV fixtures: a project whose checkout holds a small
/// `deps/` folder and a `lock` clave, plus fresh trees seeded from it.
/// `AGENT_RELAY_DIR` is process-wide and the deposit root resolves through
/// it, so these tests serialize and re-pin it after building the repo.
static DEPS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn deps_project() -> Repo {
    let (r, _g, _head) = repo("", &[("lock", "v1\n"), (".gitignore", "deps/\n")]);
    std::env::set_var("AGENT_RELAY_DIR", r.path().join(".agent-relay"));
    std::fs::create_dir_all(r.app().join("deps/pkg")).unwrap();
    std::fs::write(r.app().join("deps/pkg/x.js"), "x").unwrap();
    r
}

fn deps_guard() -> std::sync::MutexGuard<'static, ()> {
    DEPS_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn deps_state() -> State {
    State::from_config(Some(&serde_json::json!({
        "dependencias": ["deps"], "clave": ["lock"]
    })))
    .unwrap()
}

fn deps_tree(parent: &Path, name: &str, lock: &str) -> std::path::PathBuf {
    let tree = parent.join(name);
    std::fs::create_dir_all(&tree).unwrap();
    init(&tree).unwrap();
    std::fs::write(tree.join(".gitignore"), "deps/\n").unwrap();
    std::fs::write(tree.join("lock"), lock).unwrap();
    tree
}

fn held_entries(project: &Path) -> Vec<std::path::PathBuf> {
    let dir = relay_gate::tree::deposit_root(project).join("entries");
    let mut held: Vec<std::path::PathBuf> = std::fs::read_dir(&dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect()
        })
        .unwrap_or_default();
    held.sort();
    held
}

#[cfg(unix)]
fn inode(path: &Path) -> u64 {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path).unwrap().ino()
}

#[cfg(unix)]
#[test]
fn a_second_launch_takes_the_deposited_folder_by_rename_without_copying() {
    let _guard = deps_guard();
    let r = deps_project();
    let project = r.app().to_path_buf();
    let state = deps_state();
    let first = deps_tree(r.path(), "t1", "v1\n");
    relay_gate::tree::seed_worktree(&project, &first, &state, 4);
    assert_eq!(
        std::fs::read_to_string(first.join("deps/pkg/x.js")).unwrap(),
        "x"
    );
    let grown_inode = inode(&first.join("deps"));
    relay_gate::tree::return_worktree_dependencies(&project, &first, 4);
    assert!(
        !first.join("deps").exists(),
        "the folder moved to the deposit"
    );

    let second = deps_tree(r.path(), "t2", "v1\n");
    relay_gate::tree::seed_worktree(&project, &second, &state, 4);
    assert_eq!(
        inode(&second.join("deps")),
        grown_inode,
        "the second launch received the same folder by rename, not a copy"
    );
    assert_eq!(
        std::fs::read_to_string(second.join("deps/pkg/x.js")).unwrap(),
        "x"
    );
    // The checkout never changed.
    assert_eq!(
        std::fs::read_to_string(project.join("deps/pkg/x.js")).unwrap(),
        "x"
    );
    assert_eq!(
        std::fs::read_dir(project.join("deps/pkg")).unwrap().count(),
        1,
        "nothing leaked into the checkout"
    );
}

#[test]
fn a_returned_folder_keeps_its_key_seal_and_fingerprint_in_the_deposit() {
    let _guard = deps_guard();
    let r = deps_project();
    let project = r.app().to_path_buf();
    let state = deps_state();
    let first = deps_tree(r.path(), "t1", "v1\n");
    relay_gate::tree::seed_worktree(&project, &first, &state, 4);
    relay_gate::tree::return_worktree_dependencies(&project, &first, 4);

    let held = held_entries(&project);
    assert_eq!(held.len(), 1, "one folder held in the deposit");
    assert!(held[0].starts_with(relay_gate::tree::deposit_root(&project)));
    let meta: Value =
        serde_json::from_str(&std::fs::read_to_string(held[0].join("meta.json")).unwrap()).unwrap();
    assert_eq!(meta["relative"], "deps");
    assert_eq!(
        meta["seal"].as_i64(),
        Some(relay_gate::tree::seal(&project.join("deps")) as i64),
        "the seal of the origin folder is recorded"
    );
    let key = meta["key"].as_str().unwrap();
    assert_eq!(key.len(), 64, "the key is the sha256 of the clave contents");
    assert!(key.chars().all(|c| c.is_ascii_hexdigit()));
    let fp = meta["fingerprint"].as_array().unwrap();
    let x = fp.iter().find(|e| e["path"] == "pkg/x.js").unwrap();
    assert_eq!(x["kind"], "file");
    assert_eq!(x["size"], 1);
    assert!(x["mtime_nanos"].as_i64().is_some_and(|n| n > 0));
    assert!(fp.iter().any(|e| e["path"] == "" && e["kind"] == "dir"));
}

#[cfg(unix)]
#[test]
fn a_return_with_only_additions_goes_back_without_them() {
    let _guard = deps_guard();
    let r = deps_project();
    let project = r.app().to_path_buf();
    let state = deps_state();
    let first = deps_tree(r.path(), "t1", "v1\n");
    relay_gate::tree::seed_worktree(&project, &first, &state, 4);
    let grown_inode = inode(&first.join("deps"));
    std::fs::write(first.join("deps/pkg/added.js"), "new").unwrap();
    std::fs::create_dir_all(first.join("deps/newdir")).unwrap();
    std::fs::write(first.join("deps/newdir/inner.txt"), "new").unwrap();
    relay_gate::tree::return_worktree_dependencies(&project, &first, 4);
    assert_eq!(held_entries(&project).len(), 1, "the folder went back");

    let second = deps_tree(r.path(), "t2", "v1\n");
    relay_gate::tree::seed_worktree(&project, &second, &state, 4);
    assert_eq!(inode(&second.join("deps")), grown_inode);
    assert!(
        !second.join("deps/pkg/added.js").exists(),
        "additions stay behind"
    );
    assert!(
        !second.join("deps/newdir").exists(),
        "added folders stay behind"
    );
    assert_eq!(
        std::fs::read_to_string(second.join("deps/pkg/x.js")).unwrap(),
        "x"
    );
}

#[cfg(unix)]
#[test]
fn a_modified_dependency_file_keeps_the_folder_out_of_the_deposit() {
    let _guard = deps_guard();
    let r = deps_project();
    let project = r.app().to_path_buf();
    let state = deps_state();
    let first = deps_tree(r.path(), "t1", "v1\n");
    relay_gate::tree::seed_worktree(&project, &first, &state, 4);
    let grown_inode = inode(&first.join("deps"));
    std::fs::write(first.join("deps/pkg/x.js"), "xx-longer").unwrap();
    relay_gate::tree::return_worktree_dependencies(&project, &first, 4);
    assert!(
        held_entries(&project).is_empty(),
        "a touched folder never returns"
    );
    assert!(
        first.join("deps/pkg/x.js").exists(),
        "it is left for the retire"
    );

    let second = deps_tree(r.path(), "t2", "v1\n");
    relay_gate::tree::seed_worktree(&project, &second, &state, 4);
    assert_ne!(
        inode(&second.join("deps")),
        grown_inode,
        "a fresh copy instead"
    );
    assert_eq!(
        std::fs::read_to_string(second.join("deps/pkg/x.js")).unwrap(),
        "x"
    );
}

#[cfg(unix)]
#[test]
fn a_deleted_dependency_file_keeps_the_folder_out_of_the_deposit() {
    let _guard = deps_guard();
    let r = deps_project();
    let project = r.app().to_path_buf();
    let state = deps_state();
    let first = deps_tree(r.path(), "t1", "v1\n");
    relay_gate::tree::seed_worktree(&project, &first, &state, 4);
    let grown_inode = inode(&first.join("deps"));
    std::fs::remove_file(first.join("deps/pkg/x.js")).unwrap();
    relay_gate::tree::return_worktree_dependencies(&project, &first, 4);
    assert!(
        held_entries(&project).is_empty(),
        "a folder with a hole never returns"
    );

    let second = deps_tree(r.path(), "t2", "v1\n");
    relay_gate::tree::seed_worktree(&project, &second, &state, 4);
    assert_ne!(
        inode(&second.join("deps")),
        grown_inode,
        "a fresh copy instead"
    );
    assert_eq!(
        std::fs::read_to_string(second.join("deps/pkg/x.js")).unwrap(),
        "x"
    );
}

#[cfg(unix)]
#[test]
fn a_folder_whose_key_changed_in_the_worktree_is_not_deposited() {
    let _guard = deps_guard();
    let r = deps_project();
    let project = r.app().to_path_buf();
    let state = deps_state();
    let first = deps_tree(r.path(), "t1", "v1\n");
    relay_gate::tree::seed_worktree(&project, &first, &state, 4);
    let grown_inode = inode(&first.join("deps"));
    std::fs::write(first.join("lock"), "v2\n").unwrap();
    relay_gate::tree::return_worktree_dependencies(&project, &first, 4);
    assert!(
        held_entries(&project).is_empty(),
        "the seeded key no longer holds"
    );

    let second = deps_tree(r.path(), "t2", "v1\n");
    relay_gate::tree::seed_worktree(&project, &second, &state, 4);
    assert_ne!(inode(&second.join("deps")), grown_inode);
    assert_eq!(
        std::fs::read_to_string(second.join("deps/pkg/x.js")).unwrap(),
        "x"
    );
}

#[test]
fn the_deposit_keeps_at_most_the_machine_dev_cap_and_drops_other_keys_or_seals() {
    let _guard = deps_guard();
    let r = deps_project();
    let project = r.app().to_path_buf();
    let state = deps_state();
    let first = deps_tree(r.path(), "t1", "v1\n");
    relay_gate::tree::seed_worktree(&project, &first, &state, 1);
    relay_gate::tree::return_worktree_dependencies(&project, &first, 1);
    assert_eq!(held_entries(&project).len(), 1);

    // Another clave: the held folder is dropped at the next take and the
    // deposit never grows past the cap of one.
    let second = deps_tree(r.path(), "t2", "v2\n");
    relay_gate::tree::seed_worktree(&project, &second, &state, 1);
    assert!(
        held_entries(&project).is_empty(),
        "the other-key folder was dropped"
    );
    relay_gate::tree::return_worktree_dependencies(&project, &second, 1);
    assert_eq!(held_entries(&project).len(), 1, "at most the cap is held");

    // The checkout folder changes (new seal): the old folder is dropped
    // instead of being handed over.
    std::fs::write(project.join("deps/pkg/y.js"), "y").unwrap();
    let third = deps_tree(r.path(), "t3", "v2\n");
    relay_gate::tree::seed_worktree(&project, &third, &state, 1);
    assert!(
        held_entries(&project).is_empty(),
        "the other-seal folder was dropped"
    );
    assert_eq!(
        std::fs::read_to_string(third.join("deps/pkg/y.js")).unwrap(),
        "y"
    );
    relay_gate::tree::return_worktree_dependencies(&project, &third, 1);
    assert_eq!(held_entries(&project).len(), 1, "still at most the cap");
}

#[cfg(unix)]
#[test]
fn two_simultaneous_takes_never_receive_the_same_folder() {
    let _guard = deps_guard();
    let r = deps_project();
    let project = r.app().to_path_buf();
    let state = deps_state();
    let first = deps_tree(r.path(), "t1", "v1\n");
    relay_gate::tree::seed_worktree(&project, &first, &state, 4);
    let grown_inode = inode(&first.join("deps"));
    relay_gate::tree::return_worktree_dependencies(&project, &first, 4);

    let a = deps_tree(r.path(), "t2", "v1\n");
    let b = deps_tree(r.path(), "t3", "v1\n");
    let (pa, pb) = (project.clone(), project.clone());
    let (sa, sb) = (state.clone(), state.clone());
    let ta = std::thread::spawn(move || relay_gate::tree::seed_worktree(&pa, &a, &sa, 4));
    let tb = std::thread::spawn(move || relay_gate::tree::seed_worktree(&pb, &b, &sb, 4));
    ta.join().unwrap();
    tb.join().unwrap();

    let t2 = r.path().join("t2");
    let t3 = r.path().join("t3");
    assert_ne!(
        inode(&t2.join("deps")),
        inode(&t3.join("deps")),
        "distinct folders"
    );
    assert!(
        inode(&t2.join("deps")) == grown_inode || inode(&t3.join("deps")) == grown_inode,
        "exactly one of them renamed the held folder"
    );
    assert_eq!(
        std::fs::read_to_string(t2.join("deps/pkg/x.js")).unwrap(),
        "x"
    );
    assert_eq!(
        std::fs::read_to_string(t3.join("deps/pkg/x.js")).unwrap(),
        "x"
    );
}

#[test]
fn a_broken_deposit_falls_back_to_the_plain_copy_and_never_blocks() {
    let _guard = deps_guard();
    let r = deps_project();
    let project = r.app().to_path_buf();
    let state = deps_state();
    // The deposit root is a plain file: every deposit operation fails.
    let root = relay_gate::tree::deposit_root(&project);
    std::fs::create_dir_all(root.parent().unwrap()).unwrap();
    std::fs::write(&root, "not a directory").unwrap();

    let first = deps_tree(r.path(), "t1", "v1\n");
    relay_gate::tree::seed_worktree(&project, &first, &state, 4);
    assert_eq!(
        std::fs::read_to_string(first.join("deps/pkg/x.js")).unwrap(),
        "x",
        "the launch copied as today"
    );
    relay_gate::tree::return_worktree_dependencies(&project, &first, 4);
    assert!(
        first.join("deps/pkg/x.js").exists(),
        "the return lost nothing: the folder stays for the retire"
    );

    // With the pilot off nothing is seeded at all, deposit or not.
    let off = State::from_config(Some(&serde_json::json!({
        "dependencias": ["deps"], "clave": ["lock"], "piloto": false
    })))
    .unwrap();
    let second = deps_tree(r.path(), "t2", "v1\n");
    relay_gate::tree::seed_worktree(&project, &second, &off, 4);
    assert!(!second.join("deps").exists(), "piloto=false seeds nothing");
}

#[test]
fn seeding_brings_dependencies_and_caches_together() {
    let _guard = deps_guard();
    let (r, g, head) = repo("", &[("lock", "v1\n"), (".gitignore", "deps/\ncache/\n")]);
    std::env::set_var("AGENT_RELAY_DIR", r.path().join(".agent-relay"));
    let project = r.app().to_path_buf();
    std::fs::create_dir_all(project.join("deps/pkg")).unwrap();
    std::fs::write(project.join("deps/pkg/x.js"), "x").unwrap();
    let state = State::from_config(Some(&serde_json::json!({
        "dependencias": ["deps"], "caches": ["cache"], "clave": ["lock"]
    })))
    .unwrap();
    // Publish a cache: a run whose phase fills `cache/` stores it under the
    // lock key, exactly as a gate run does.
    let first = run(
        &setup(
            r.path(),
            g.path(),
            &head,
            "mkdir -p cache && printf cached > cache/marker",
            state.clone(),
        ),
        &GitCli,
        true,
    )
    .unwrap();
    assert_eq!(first.run.code, 0, "{}", first.run.output);

    let tree = deps_tree(r.path(), "t1", "v1\n");
    std::fs::write(tree.join(".gitignore"), "deps/\ncache/\n").unwrap();
    let seeded = relay_gate::tree::seed_worktree(&project, &tree, &state, 4);
    assert!(seeded);
    assert_eq!(
        std::fs::read_to_string(tree.join("deps/pkg/x.js")).unwrap(),
        "x",
        "the dependency arrived"
    );
    assert_eq!(
        std::fs::read_to_string(tree.join("cache/marker")).unwrap(),
        "cached",
        "the cache arrived too"
    );
}

#[cfg(unix)] // real symlinks: on Windows `enlazar` copies, so "a link is not a dependency" cannot arise
#[test]
fn a_missing_or_linked_dependency_needs_the_install() {
    let base = tempfile::tempdir().unwrap();
    let project = base.path().join("app");
    let tree = base.path().join("tree");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::create_dir_all(&tree).unwrap();
    std::fs::write(project.join("lock"), "1").unwrap();
    std::fs::write(tree.join("lock"), "1").unwrap();
    let st = State::from_config(Some(&serde_json::json!({
        "dependencias": ["deps"], "clave": ["lock"], "instalar": "true"
    })))
    .unwrap();
    assert!(
        st.needs_install(&project, &tree),
        "absent dependency installs"
    );
    std::os::unix::fs::symlink(&project, tree.join("deps")).unwrap();
    assert!(
        st.needs_install(&project, &tree),
        "a link is not a dependency"
    );
    std::fs::remove_file(tree.join("deps")).unwrap();
    std::fs::create_dir_all(tree.join("deps")).unwrap();
    assert!(
        !st.needs_install(&project, &tree),
        "same key, cloned: no install"
    );
}

/// GATE-TARGET-SEMBRADO: a first tree publishes its `target/` to the
/// store under the lock key; a second tree starts seeded with it and the
/// seeding sanitize drops the first tree's build-script output; with
/// `piloto = false` the same store copies nothing.
#[test]
fn a_second_tree_is_seeded_from_the_store_and_a_switched_off_pilot_copies_nothing() {
    let (r, g, head) = repo(
        "",
        &[("Cargo.lock", "lock1\n"), (".gitignore", "target/\n")],
    );
    let on = State::from_config(Some(&serde_json::json!({
        "caches": ["target"], "clave": ["Cargo.lock"]
    })))
    .unwrap();
    let make = "mkdir -p target/debug/deps \
        target/debug/build/recyc/aa11/out target/debug/build/recyc/aa11/fingerprint \
        && printf warm > target/debug/deps/marker \
        && printf foreign > target/debug/build/recyc/aa11/out/bindgen.rs \
        && printf x > target/debug/build/recyc/aa11/fingerprint/run-build-script-x";
    let first = run(
        &setup(r.path(), g.path(), &head, make, on.clone()),
        &GitCli,
        true,
    )
    .unwrap();
    assert_eq!(first.run.code, 0, "{}", first.run.output);
    assert!(!first.seeded, "an empty store seeds nothing");

    let check = "if test -f target/debug/deps/marker; then echo seeded-marker; fi; \
        if test ! -e target/debug/build/recyc/aa11/out/bindgen.rs; then echo foreign-gone; fi; true";
    let second = run(&setup(r.path(), g.path(), &head, check, on), &GitCli, true).unwrap();
    assert_eq!(second.run.code, 0, "{}", second.run.output);
    assert!(
        second.seeded,
        "the second tree starts seeded from the store"
    );
    assert!(
        second.run.output.contains("seeded-marker"),
        "the stored target arrived: {}",
        second.run.output
    );
    assert!(
        second.run.output.contains("foreign-gone"),
        "the origin tree's build output was sanitized away: {}",
        second.run.output
    );

    let off = State::from_config(Some(&serde_json::json!({
        "caches": ["target"], "clave": ["Cargo.lock"], "piloto": false
    })))
    .unwrap();
    let third = run(&setup(r.path(), g.path(), &head, check, off), &GitCli, true).unwrap();
    assert!(!third.seeded, "piloto=false seeds nothing");
    assert!(
        !third.run.output.contains("seeded-marker"),
        "nothing changed with the pilot off: {}",
        third.run.output
    );
}

/// GATE-TARGET-SEMBRADO: the `gate.finished` row records whether the tree
/// started seeded, so the pilot measures off the book.
#[test]
fn the_gate_row_records_whether_the_tree_started_seeded() {
    let phase = "if test -f target/debug/deps/marker; then echo was-seeded; fi; \
        mkdir -p r target/debug/deps \
        && printf warm > target/debug/deps/marker \
        && cp fx/pass.xml r/a.xml";
    let config = format!(
        "gate = \"{phase}\"\njunit = \"r/a.xml\"\n[estado]\ncaches = [\"target\"]\nclave = [\"Cargo.lock\"]\n"
    );
    let (r, g, head) = repo(
        &config,
        &[("Cargo.lock", "lock1\n"), (".gitignore", "target/\n")],
    );
    let first = full(&request(r.path(), g.path(), &head), &GitCli, r.path()).unwrap();
    assert!(!first.output.contains("was-seeded"), "{}", first.output);
    assert_eq!(book(g.path())[0]["sembrado"], false);

    std::fs::write(r.path().join("app/second.txt"), "2\n").unwrap();
    r.git(&["add", "."]).unwrap();
    r.git(&["commit", "-q", "-m", "second"]).unwrap();
    let head2 = r.git(&["rev-parse", "HEAD"]).unwrap();
    let second = full(&request(r.path(), g.path(), &head2), &GitCli, r.path()).unwrap();
    assert!(second.output.contains("was-seeded"), "{}", second.output);
    assert_eq!(book(g.path())[1]["sembrado"], true);
}

fn en_sitio_state() -> State {
    State::from_config(Some(&serde_json::json!({
        "caches": ["target"], "clave": ["Cargo.lock"], "en_sitio": true
    })))
    .unwrap()
}

fn pwd_of(output: &str) -> String {
    output
        .lines()
        .find_map(|l| l.strip_prefix("PWD="))
        .unwrap()
        .to_string()
}

/// GATE-TARGET-EN-SITIO: two gate runs in a row take the same fixed
/// path, the second sees the first run's cache, and only then is it
/// seeded.
#[test]
fn en_sitio_reuses_the_fixed_path_and_marks_seeded_only_when_a_cache_was_kept() {
    // No `.gitignore` for `target/`: a kept cache is not dirt either way.
    let (r, g, head) = repo("", &[("Cargo.lock", "lock1\n")]);
    let make = "echo PWD=$(pwd) && mkdir -p target/debug/deps \
                && printf warm > target/debug/deps/marker";
    let first = run(
        &setup(r.path(), g.path(), &head, make, en_sitio_state()),
        &GitCli,
        true,
    )
    .unwrap();
    assert_eq!(first.run.code, 0, "{}", first.run.output);
    assert!(!first.seeded, "a fresh fixed slot keeps no cache yet");

    let check = "echo PWD=$(pwd) && \
                 if test -f target/debug/deps/marker; then echo seeded-marker; fi; true";
    let second = run(
        &setup(r.path(), g.path(), &head, check, en_sitio_state()),
        &GitCli,
        true,
    )
    .unwrap();
    assert_eq!(second.run.code, 0, "{}", second.run.output);
    assert_eq!(
        pwd_of(&first.run.output),
        pwd_of(&second.run.output),
        "the fixed path is reused: {}",
        second.run.output
    );
    assert!(second.seeded, "a kept non-empty cache seeds the run");
    assert!(second.run.output.contains("seeded-marker"));
}

/// GATE-TARGET-EN-SITIO: a loose file, `target/tmp`, `target/nextest`
/// and the previous JUnit do not reach the next run, while the
/// compilation cache does.
#[test]
fn en_sitio_drops_loose_tmp_nextest_and_junit_leftovers_before_the_phases() {
    let (r, g, head) = repo(
        "",
        &[("Cargo.lock", "lock1\n"), (".gitignore", "target/\n")],
    );
    let mut first_setup = setup(
        r.path(),
        g.path(),
        &head,
        "echo PWD=$(pwd) && printf loose > suelto.txt \
         && mkdir -p target/tmp target/nextest target/debug/deps r \
         && printf x > target/tmp/rest && printf x > target/nextest/rest \
         && printf warm > target/debug/deps/marker && cp fx/pass.xml r/a.xml",
        en_sitio_state(),
    );
    first_setup.junit = vec!["r/a.xml".to_string()];
    let first = run(&first_setup, &GitCli, true).unwrap();
    assert_eq!(first.run.code, 0, "{}", first.run.output);

    let mut second_setup = setup(
        r.path(),
        g.path(),
        &head,
        "echo PWD=$(pwd) && \
         if test ! -e suelto.txt; then echo loose-gone; fi; \
         if test ! -e target/tmp/rest; then echo tmp-gone; fi; \
         if test ! -e target/nextest/rest; then echo nextest-gone; fi; \
         if test ! -e r/a.xml; then echo junit-gone; fi; \
         if test -f target/debug/deps/marker; then echo cache-kept; fi; true",
        en_sitio_state(),
    );
    second_setup.junit = vec!["r/a.xml".to_string()];
    let second = run(&second_setup, &GitCli, true).unwrap();
    assert_eq!(second.run.code, 0, "{}", second.run.output);
    assert_eq!(pwd_of(&first.run.output), pwd_of(&second.run.output));
    for gone in [
        "loose-gone",
        "tmp-gone",
        "nextest-gone",
        "junit-gone",
        "cache-kept",
    ] {
        assert!(
            second.run.output.contains(gone),
            "{gone}: {}",
            second.run.output
        );
    }
    assert!(second.seeded);
}

/// GATE-TARGET-EN-SITIO: changing a `clave` file empties the kept
/// caches; the new clave is then the one kept for the next run.
#[test]
fn en_sitio_empties_the_cache_when_a_clave_file_changes() {
    let (r, g, head) = repo(
        "",
        &[("Cargo.lock", "lock1\n"), (".gitignore", "target/\n")],
    );
    let make = "mkdir -p target/debug/deps && printf warm > target/debug/deps/marker";
    let first = run(
        &setup(r.path(), g.path(), &head, make, en_sitio_state()),
        &GitCli,
        true,
    )
    .unwrap();
    assert_eq!(first.run.code, 0, "{}", first.run.output);

    std::fs::write(r.path().join("app/Cargo.lock"), "lock2\n").unwrap();
    r.git(&["add", "."]).unwrap();
    r.git(&["commit", "-q", "-m", "lock2"]).unwrap();
    let head2 = r.git(&["rev-parse", "HEAD"]).unwrap();

    let check_and_remake = "if test ! -f target/debug/deps/marker; then echo cache-emptied; fi; \
                            mkdir -p target/debug/deps && printf warm > target/debug/deps/marker";
    let second = run(
        &setup(
            r.path(),
            g.path(),
            &head2,
            check_and_remake,
            en_sitio_state(),
        ),
        &GitCli,
        true,
    )
    .unwrap();
    assert_eq!(second.run.code, 0, "{}", second.run.output);
    assert!(second.run.output.contains("cache-emptied"));
    assert!(!second.seeded, "an emptied cache seeds nothing");

    let third = run(
        &setup(
            r.path(),
            g.path(),
            &head2,
            "if test -f target/debug/deps/marker; then echo cache-kept; fi; true",
            en_sitio_state(),
        ),
        &GitCli,
        true,
    )
    .unwrap();
    assert_eq!(third.run.code, 0, "{}", third.run.output);
    assert!(third.run.output.contains("cache-kept"));
    assert!(third.seeded, "the new clave is recorded for the next run");
}

/// GATE-TARGET-EN-SITIO: past the (injectable) size ceiling the kept
/// caches are emptied; at or under it they are kept.
#[test]
fn en_sitio_empties_the_cache_when_it_passes_the_injected_size_ceiling() {
    let (r, g, head) = repo(
        "",
        &[("Cargo.lock", "lock1\n"), (".gitignore", "target/\n")],
    );
    let mut small = en_sitio_state();
    small.cache_max_bytes = 4;
    let first = run(
        &setup(
            r.path(),
            g.path(),
            &head,
            "mkdir -p target/debug/deps && printf 0123456789 > target/debug/deps/marker",
            small.clone(),
        ),
        &GitCli,
        true,
    )
    .unwrap();
    assert_eq!(first.run.code, 0, "{}", first.run.output);

    let second = run(
        &setup(
            r.path(),
            g.path(),
            &head,
            "if test ! -f target/debug/deps/marker; then echo cache-emptied; fi; \
             mkdir -p target/debug/deps && printf x > target/debug/deps/marker",
            small.clone(),
        ),
        &GitCli,
        true,
    )
    .unwrap();
    assert_eq!(second.run.code, 0, "{}", second.run.output);
    assert!(second.run.output.contains("cache-emptied"));
    assert!(!second.seeded);

    let third = run(
        &setup(
            r.path(),
            g.path(),
            &head,
            "if test -f target/debug/deps/marker; then echo cache-kept; fi; true",
            small,
        ),
        &GitCli,
        true,
    )
    .unwrap();
    assert_eq!(third.run.code, 0, "{}", third.run.output);
    assert!(third.run.output.contains("cache-kept"));
    assert!(third.seeded, "one byte is under the injected ceiling");
}

/// GATE-TARGET-EN-SITIO: when the previous run's `clave` fingerprint
/// cannot be checked (its record is gone), the caches are emptied.
#[test]
fn en_sitio_empties_the_cache_when_the_clave_cannot_be_checked() {
    let (r, g, head) = repo(
        "",
        &[("Cargo.lock", "lock1\n"), (".gitignore", "target/\n")],
    );
    let first = run(
        &setup(
            r.path(),
            g.path(),
            &head,
            "mkdir -p target/debug/deps && printf warm > target/debug/deps/marker",
            en_sitio_state(),
        ),
        &GitCli,
        true,
    )
    .unwrap();
    assert_eq!(first.run.code, 0, "{}", first.run.output);
    let record = relay_gate::tree::warm_root(&r.path().join("app")).join("0.clave-en-sitio.txt");
    assert!(
        record.is_file(),
        "the first run records the clave fingerprint"
    );
    std::fs::remove_file(&record).unwrap();

    let second = run(
        &setup(
            r.path(),
            g.path(),
            &head,
            "if test ! -f target/debug/deps/marker; then echo cache-emptied; fi; true",
            en_sitio_state(),
        ),
        &GitCli,
        true,
    )
    .unwrap();
    assert_eq!(second.run.code, 0, "{}", second.run.output);
    assert!(second.run.output.contains("cache-emptied"));
    assert!(!second.seeded);
}

/// GATE-TARGET-EN-SITIO (review round 1): an `en_sitio`-off run in the
/// same slot (taken via `dependencias`) that repopulates the cache under
/// another clave forgets the clave record, so the next `en_sitio` run
/// with the first clave does not keep that cache as if it were its own.
#[test]
fn en_sitio_off_run_forgets_the_record_and_the_next_en_sitio_run_empties() {
    let (r, g, head) = repo(
        "",
        &[
            ("Cargo.lock", "lock1\n"),
            (".gitignore", "target/\nvendor/\n"),
        ],
    );
    let p = r.path().join("app");
    std::fs::create_dir_all(p.join("vendor")).unwrap();
    std::fs::write(p.join("vendor/v.txt"), "v\n").unwrap();
    let record = relay_gate::tree::warm_root(&p).join("0.clave-en-sitio.txt");

    let first = run(
        &setup(
            r.path(),
            g.path(),
            &head,
            "echo PWD=$(pwd) && mkdir -p target/debug/deps \
             && printf a > target/debug/deps/marker-a",
            en_sitio_state(),
        ),
        &GitCli,
        true,
    )
    .unwrap();
    assert_eq!(first.run.code, 0, "{}", first.run.output);
    assert!(record.is_file(), "the en_sitio run records its clave");

    std::fs::write(p.join("Cargo.lock"), "lock2\n").unwrap();
    r.git(&["add", "."]).unwrap();
    r.git(&["commit", "-q", "-m", "lock2"]).unwrap();
    let head2 = r.git(&["rev-parse", "HEAD"]).unwrap();

    let off = State::from_config(Some(&serde_json::json!({
        "dependencias": ["vendor"], "caches": ["target"],
        "clave": ["Cargo.lock"], "en_sitio": false
    })))
    .unwrap();
    let second = run(
        &setup(
            r.path(),
            g.path(),
            &head2,
            "echo PWD=$(pwd) && \
             if test ! -f target/debug/deps/marker-a; then echo a-gone; fi; \
             mkdir -p target/debug/deps && printf b > target/debug/deps/marker-b",
            off,
        ),
        &GitCli,
        true,
    )
    .unwrap();
    assert_eq!(second.run.code, 0, "{}", second.run.output);
    assert_eq!(pwd_of(&first.run.output), pwd_of(&second.run.output));
    assert!(second.run.output.contains("a-gone"));
    assert!(
        !record.exists(),
        "the en_sitio-off run forgets the clave record"
    );

    let third = run(
        &setup(
            r.path(),
            g.path(),
            &head,
            "echo PWD=$(pwd) && \
             if test ! -f target/debug/deps/marker-b; then echo cache-emptied; fi; true",
            en_sitio_state(),
        ),
        &GitCli,
        true,
    )
    .unwrap();
    assert_eq!(third.run.code, 0, "{}", third.run.output);
    assert_eq!(pwd_of(&first.run.output), pwd_of(&third.run.output));
    assert!(
        third.run.output.contains("cache-emptied"),
        "the cache built outside en_sitio is not kept as clave A's: {}",
        third.run.output
    );
    assert!(!third.seeded);
}

/// GATE-TARGET-EN-SITIO (review round 1): with `gate == false` (as in
/// `merge_previo`) a warm slot taken via `dependencias` behaves as if
/// `en_sitio` were off, even with `piloto` and `en_sitio` on: it clones
/// and publishes the caches as today, and forgets the clave record.
#[test]
fn en_sitio_without_gate_clones_publishes_and_forgets_the_record() {
    let (r, g, head) = repo(
        "",
        &[
            ("Cargo.lock", "lock1\n"),
            (".gitignore", "target/\nvendor/\n"),
        ],
    );
    let p = r.path().join("app");
    std::fs::create_dir_all(p.join("vendor")).unwrap();
    std::fs::write(p.join("vendor/v.txt"), "v\n").unwrap();
    let record = relay_gate::tree::warm_root(&p).join("0.clave-en-sitio.txt");
    let on = State::from_config(Some(&serde_json::json!({
        "caches": ["target"], "clave": ["Cargo.lock"]
    })))
    .unwrap();

    // Seed the store from a plain temporary run that publishes.
    let stored = run(
        &setup(
            r.path(),
            g.path(),
            &head,
            "mkdir -p target/debug/deps && printf stored > target/debug/deps/store-marker",
            on.clone(),
        ),
        &GitCli,
        true,
    )
    .unwrap();
    assert_eq!(stored.run.code, 0, "{}", stored.run.output);

    let con_todo = State::from_config(Some(&serde_json::json!({
        "dependencias": ["vendor"], "caches": ["target"],
        "clave": ["Cargo.lock"], "piloto": true, "en_sitio": true
    })))
    .unwrap();
    let fixed = run(
        &setup(
            r.path(),
            g.path(),
            &head,
            "echo PWD=$(pwd) && \
             if test ! -f target/debug/deps/store-marker; then echo store-not-cloned; fi; \
             if test -f vendor/v.txt; then echo has-vendor; fi; \
             mkdir -p target/debug/deps && printf en-sitio > target/debug/deps/fixed-marker",
            con_todo.clone(),
        ),
        &GitCli,
        true,
    )
    .unwrap();
    assert_eq!(fixed.run.code, 0, "{}", fixed.run.output);
    assert!(fixed.run.output.contains("store-not-cloned"));
    assert!(fixed.run.output.contains("has-vendor"));
    assert!(record.is_file(), "the gate en_sitio run records its clave");

    let not_gate = run(
        &setup(
            r.path(),
            g.path(),
            &head,
            "echo PWD=$(pwd) && \
             if test -f target/debug/deps/store-marker; then echo store-cloned; fi; \
             if test ! -f target/debug/deps/fixed-marker; then echo fixed-gone; fi; \
             if test -f vendor/v.txt; then echo has-vendor; fi; \
             mkdir -p target/debug/deps && printf publicado > target/debug/deps/published-marker",
            con_todo,
        ),
        &GitCli,
        false,
    )
    .unwrap();
    assert_eq!(not_gate.run.code, 0, "{}", not_gate.run.output);
    assert_eq!(pwd_of(&fixed.run.output), pwd_of(&not_gate.run.output));
    assert!(
        not_gate.run.output.contains("store-cloned"),
        "gate=false clones the caches as today: {}",
        not_gate.run.output
    );
    assert!(not_gate.run.output.contains("fixed-gone"));
    assert!(not_gate.run.output.contains("has-vendor"));
    assert!(not_gate.seeded, "the cloned cache seeds the run");
    assert!(
        !record.exists(),
        "the gate=false run forgets the clave record"
    );

    // And it published: a later plain run clones what it left.
    let after = run(
        &setup(
            r.path(),
            g.path(),
            &head,
            "if test -f target/debug/deps/published-marker; then echo published-cloned; fi; true",
            on,
        ),
        &GitCli,
        true,
    )
    .unwrap();
    assert_eq!(after.run.code, 0, "{}", after.run.output);
    assert!(
        after.run.output.contains("published-cloned"),
        "gate=false publishes the caches as today: {}",
        after.run.output
    );
    assert!(after.seeded);
}

/// GATE-TARGET-EN-SITIO: a busy fixed slot is never shared — the run
/// takes another slot — and with no slot free the gate uses its
/// temporary tree, as today.
#[test]
fn en_sitio_busy_slot_takes_another_path_and_no_free_slot_uses_a_temp_tree() {
    let (r, g, head) = repo(
        "",
        &[("Cargo.lock", "lock1\n"), (".gitignore", "target/\n")],
    );
    let p = r.path().join("app");
    let first = run(
        &setup(
            r.path(),
            g.path(),
            &head,
            "echo PWD=$(pwd) && mkdir -p target/debug/deps \
             && printf warm > target/debug/deps/marker",
            en_sitio_state(),
        ),
        &GitCli,
        true,
    )
    .unwrap();
    assert_eq!(first.run.code, 0, "{}", first.run.output);
    let first_pwd = pwd_of(&first.run.output);

    let root = relay_gate::tree::warm_root(&p);
    let mut busy: Vec<std::fs::File> = Vec::new();
    for i in 0..relay_gate::tree::SLOTS {
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(root.join(format!("{i}.lock")))
            .unwrap();
        file.lock().unwrap();
        busy.push(file);
        if i == 0 {
            let second = run(
                &setup(
                    r.path(),
                    g.path(),
                    &head,
                    "echo PWD=$(pwd) && \
                     if test ! -f target/debug/deps/marker; then echo no-shared-cache; fi; true",
                    en_sitio_state(),
                ),
                &GitCli,
                true,
            )
            .unwrap();
            assert_eq!(second.run.code, 0, "{}", second.run.output);
            let second_pwd = pwd_of(&second.run.output);
            assert_ne!(second_pwd, first_pwd, "a busy slot is not shared");
            assert!(
                second_pwd.contains(".gate-tibio"),
                "another fixed slot: {second_pwd}"
            );
            assert!(second.run.output.contains("no-shared-cache"));
            assert!(!second.seeded);
        }
    }
    let third = run(
        &setup(
            r.path(),
            g.path(),
            &head,
            "echo PWD=$(pwd) && \
             if test ! -f target/debug/deps/marker; then echo cold-temp; fi; true",
            en_sitio_state(),
        ),
        &GitCli,
        true,
    )
    .unwrap();
    assert_eq!(third.run.code, 0, "{}", third.run.output);
    let third_pwd = pwd_of(&third.run.output);
    assert!(
        !third_pwd.contains(".gate-tibio"),
        "no free slot: the temporary tree, as today: {third_pwd}"
    );
    assert!(third.run.output.contains("cold-temp"));
    assert!(!third.seeded);
    drop(busy);
}

/// GATE-TARGET-EN-SITIO: without the key, or with `gate == false`, runs
/// keep today's path and behaviour — a fresh temporary tree each time.
#[test]
fn without_en_sitio_or_without_gate_the_tree_is_todays_temp_tree() {
    // The second arm carries the pilot off so the temp fallback clones
    // nothing, as today for that state: only the path is under test.
    let en_sitio_sin_piloto = State::from_config(Some(&serde_json::json!({
        "caches": ["target"], "clave": ["Cargo.lock"],
        "piloto": false, "en_sitio": true
    })))
    .unwrap();
    for (state, gate) in [(state(&[]), true), (en_sitio_sin_piloto, false)] {
        let (r, g, head) = repo("", &[(".gitignore", "target/\n")]);
        let make = "echo PWD=$(pwd) && mkdir -p target/debug/deps \
                    && printf warm > target/debug/deps/marker";
        let first = run(
            &setup(r.path(), g.path(), &head, make, state.clone()),
            &GitCli,
            gate,
        )
        .unwrap();
        assert_eq!(first.run.code, 0, "{}", first.run.output);
        let second = run(
            &setup(
                r.path(),
                g.path(),
                &head,
                "echo PWD=$(pwd) && \
                 if test ! -f target/debug/deps/marker; then echo cold-temp; fi; true",
                state,
            ),
            &GitCli,
            gate,
        )
        .unwrap();
        assert_eq!(second.run.code, 0, "{}", second.run.output);
        assert_ne!(
            pwd_of(&first.run.output),
            pwd_of(&second.run.output),
            "gate={gate}: a temp tree per run"
        );
        assert!(
            second.run.output.contains("cold-temp"),
            "gate={gate}: {}",
            second.run.output
        );
        assert!(!second.seeded);
    }
}

/// GATE-TARGET-EN-SITIO with `piloto = false`: only the caches are
/// reused in the fixed slot — dependencies never arrive, and nothing
/// is published to the store for a later temp run to clone.
#[test]
fn en_sitio_with_the_pilot_off_reuses_only_the_caches_and_publishes_nothing() {
    let (r, g, head) = repo(
        "",
        &[
            ("Cargo.lock", "lock1\n"),
            (".gitignore", "target/\nvendor/\n"),
        ],
    );
    let p = r.path().join("app");
    std::fs::create_dir_all(p.join("vendor")).unwrap();
    std::fs::write(p.join("vendor/v.txt"), "v\n").unwrap();
    let off = State::from_config(Some(&serde_json::json!({
        "dependencias": ["vendor"], "caches": ["target"],
        "clave": ["Cargo.lock"], "piloto": false, "en_sitio": true
    })))
    .unwrap();
    assert!(off.dependencies.is_empty());

    let first = run(
        &setup(
            r.path(),
            g.path(),
            &head,
            "echo PWD=$(pwd) && \
             if test -e vendor/v.txt; then echo has-vendor; fi; \
             mkdir -p target/debug/deps && printf warm > target/debug/deps/marker",
            off.clone(),
        ),
        &GitCli,
        true,
    )
    .unwrap();
    assert_eq!(first.run.code, 0, "{}", first.run.output);
    assert!(!first.run.output.contains("has-vendor"));

    let second = run(
        &setup(
            r.path(),
            g.path(),
            &head,
            "echo PWD=$(pwd) && \
             if test -f target/debug/deps/marker; then echo cache-kept; fi; true",
            off,
        ),
        &GitCli,
        true,
    )
    .unwrap();
    assert_eq!(second.run.code, 0, "{}", second.run.output);
    assert_eq!(pwd_of(&first.run.output), pwd_of(&second.run.output));
    assert!(second.run.output.contains("cache-kept"));
    assert!(second.seeded);

    // The fixed runs published nothing: a plain temp run clones nothing.
    let on = State::from_config(Some(&serde_json::json!({
        "caches": ["target"], "clave": ["Cargo.lock"]
    })))
    .unwrap();
    let third = run(
        &setup(
            r.path(),
            g.path(),
            &head,
            "if test ! -f target/debug/deps/marker; then echo store-empty; fi; true",
            on,
        ),
        &GitCli,
        true,
    )
    .unwrap();
    assert_eq!(third.run.code, 0, "{}", third.run.output);
    assert!(third.run.output.contains("store-empty"));
    assert!(!third.seeded);
}

/// GATE-TARGET-EN-SITIO: in a fixed slot the caches are never cloned
/// from the store, even when the store holds this clave's cache.
#[test]
fn en_sitio_fixed_slot_never_clones_caches_from_the_store() {
    let (r, g, head) = repo(
        "",
        &[("Cargo.lock", "lock1\n"), (".gitignore", "target/\n")],
    );
    let on = State::from_config(Some(&serde_json::json!({
        "caches": ["target"], "clave": ["Cargo.lock"]
    })))
    .unwrap();
    let stored = run(
        &setup(
            r.path(),
            g.path(),
            &head,
            "mkdir -p target/debug/deps && printf stored > target/debug/deps/store-marker",
            on,
        ),
        &GitCli,
        true,
    )
    .unwrap();
    assert_eq!(stored.run.code, 0, "{}", stored.run.output);

    let fixed = run(
        &setup(
            r.path(),
            g.path(),
            &head,
            "echo PWD=$(pwd) && \
             if test ! -f target/debug/deps/store-marker; then echo store-not-cloned; fi; \
             mkdir -p target/debug/deps && printf fixed > target/debug/deps/fixed-marker",
            en_sitio_state(),
        ),
        &GitCli,
        true,
    )
    .unwrap();
    assert_eq!(fixed.run.code, 0, "{}", fixed.run.output);
    assert!(fixed.run.output.contains("store-not-cloned"));
    assert!(!fixed.seeded);

    let again = run(
        &setup(
            r.path(),
            g.path(),
            &head,
            "if test -f target/debug/deps/fixed-marker; then echo fixed-kept; fi; \
             if test ! -f target/debug/deps/store-marker; then echo store-still-absent; fi; true",
            en_sitio_state(),
        ),
        &GitCli,
        true,
    )
    .unwrap();
    assert_eq!(again.run.code, 0, "{}", again.run.output);
    assert!(again.run.output.contains("fixed-kept"));
    assert!(again.run.output.contains("store-still-absent"));
    assert!(again.seeded);
}

/// A fake `gh` on PATH: `pr view` says MERGED once `marker` exists and
/// OPEN before, so a phase can merge its own PR mid-run.
fn gh_falso(bin: &Path, marker: &Path) {
    std::fs::create_dir_all(bin).unwrap();
    let script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = pr ] && [ \"$2\" = view ]; then\n\
         if [ -e '{}' ]; then printf '{{\"state\":\"MERGED\",\"mergeCommit\":null}}'; \
         else printf '{{\"state\":\"OPEN\",\"mergeCommit\":null}}'; fi\n\
         else echo 'gh falso: no' >&2; exit 1; fi\n",
        marker.display()
    );
    // On Windows a shebang script on PATH is not executable: the double
    // goes through `write_double`, which writes the `.cmd` spelling.
    let cmd = format!(
        "@echo off\n\
         if not \"%~1\"==\"pr\" exit /b 1\n\
         if not \"%~2\"==\"view\" exit /b 1\n\
         if exist \"{}\" echo {{\"state\":\"MERGED\",\"mergeCommit\":null}}\n\
         if not exist \"{}\" echo {{\"state\":\"OPEN\",\"mergeCommit\":null}}\n",
        marker.display(),
        marker.display()
    );
    relay_core::testkit::bin::write_double(bin, "gh", &script, &cmd);
}

// GATE-CANCELA-MERGEADA: a PR merged mid-run aborts at the next phase
// boundary with motive `pr-mergeada` and no verdict; an open PR and a
// run without a PR go complete. One test on purpose: the fake `gh`
// rides the process PATH, so the scenarios must not race each other.
#[test]
fn a_pr_merged_mid_run_aborts_at_the_next_phase_boundary() {
    let _path_guard = PATH_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let bin = tempfile::tempdir().unwrap();
    let bin = bin.path().join("bin");
    let viejo = std::env::var("PATH").ok();
    let con_gh = |marker: &Path| {
        gh_falso(&bin, marker);
        let mut rutas = vec![bin.to_path_buf()];
        if let Some(v) = &viejo {
            rutas.extend(std::env::split_paths(v));
        }
        std::env::set_var("PATH", std::env::join_paths(rutas).unwrap_or_default());
    };
    let sin_gh = |viejo: &Option<String>| match viejo {
        Some(v) => std::env::set_var("PATH", v),
        None => std::env::remove_var("PATH"),
    };
    let dos_fases = |out: &Path, marca: bool| {
        let toca = if marca {
            format!(
                " && touch {}",
                relay_core::testkit::bin::shell_path(&out.join("mergeada.txt"))
            )
        } else {
            String::new()
        };
        format!(
            "gate = [\"mkdir -p r && cp fx/pass.xml r/a.xml{toca}\", \
             \"echo fase2 >> {}\"]\njunit = \"r/a.xml\"\n",
            relay_core::testkit::bin::shell_path(&out.join("segunda.txt"))
        )
    };

    // Merged between phase 1 and phase 2: abort there, no verdict.
    let out_a = tempfile::tempdir().unwrap();
    let (r, g, head) = repo(&dos_fases(out_a.path(), true), &[]);
    con_gh(&out_a.path().join("mergeada.txt"));
    let req = FullRequest {
        pr: Some(9),
        ..request(r.path(), g.path(), &head)
    };
    let corrida = full(&req, &GitCli, r.path());
    sin_gh(&viejo);
    let report = corrida.unwrap();
    let Outcome::Timeout { detail } = &report.outcome else {
        panic!(
            "esperaba aborto de infraestructura, fue {:?}",
            report.outcome
        );
    };
    assert!(detail.contains("pr-mergeada"), "{detail}");
    assert!(detail.contains("#9"), "{detail}");
    assert!(
        !out_a.path().join("segunda.txt").exists(),
        "phase 2 never ran"
    );
    assert!(report.output.contains("#9"), "{}", report.output);
    let row = &book(g.path())[0];
    assert_eq!(row["motivo"], "pr-mergeada");
    assert_eq!(row["resultado"], "tope", "infraestructura, sin veredicto");

    // Open PR: the run goes complete.
    let out_b = tempfile::tempdir().unwrap();
    let (r, g, head) = repo(&dos_fases(out_b.path(), false), &[]);
    con_gh(&out_b.path().join("mergeada.txt"));
    let req = FullRequest {
        pr: Some(9),
        ..request(r.path(), g.path(), &head)
    };
    let corrida = full(&req, &GitCli, r.path());
    sin_gh(&viejo);
    let report = corrida.unwrap();
    assert_eq!(report.outcome, Outcome::Ok);
    assert!(out_b.path().join("segunda.txt").exists(), "phase 2 ran");
    assert_eq!(book(g.path())[0]["resultado"], "ok");

    // No PR (commit verification, base): never asks, runs complete even
    // though the marker the forge would read as merged exists.
    let out_c = tempfile::tempdir().unwrap();
    let (r, g, head) = repo(&dos_fases(out_c.path(), true), &[]);
    con_gh(&out_c.path().join("mergeada.txt"));
    let corrida = full(&request(r.path(), g.path(), &head), &GitCli, r.path());
    sin_gh(&viejo);
    let report = corrida.unwrap();
    assert_eq!(report.outcome, Outcome::Ok);
    assert!(out_c.path().join("segunda.txt").exists(), "phase 2 ran");
}
