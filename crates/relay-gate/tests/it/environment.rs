//! The gate tells machine-dependent tests apart from regressions.
//!
//! After a gate run with failures, only the failed tests are re-run alone
//! on the same tree: what passes alone keeps a green row (`ok` /
//! `ok-incremental`) with the `environment-dependent: <tests>` motive and the
//! notice naming the tests, what repeats alone stays red with today's detail. No test names, machines or
//! thresholds anywhere: the rerun is behavioral.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_gate::book::veredicto_cosechable;
use relay_gate::delivery::{book_path, deliver, full, green, FullRequest, Outcome, Request};
use relay_git::arbol::GitCli;
use serde_json::Value;
use std::path::Path;
use std::process::Command;

const FAIL_ONE: &str = r#"<testsuite tests="1" failures="1" errors="0"><testcase classname="m" name="roto"><failure message="x"/></testcase></testsuite>"#;
const SOLO_PASS_ONE: &str = r#"<testsuite tests="1" failures="0" errors="0"><testcase classname="m" name="roto"/></testsuite>"#;
const SOLO_FAIL_ONE: &str = FAIL_ONE;

const FAIL_TWO: &str = r#"<testsuite tests="2" failures="2" errors="0"><testcase classname="m" name="flaky"><failure message="x"/></testcase><testcase classname="m" name="solid"><failure message="y"/></testcase></testsuite>"#;
const SOLO_MIXED: &str = r#"<testsuite tests="2" failures="1" errors="0"><testcase classname="m" name="flaky"/><testcase classname="m" name="solid"><failure message="y"/></testcase></testsuite>"#;

const FAIL_FOUR: &str = r#"<testsuite tests="4" failures="4" errors="0"><testcase classname="m" name="t1"><failure message="x"/></testcase><testcase classname="m" name="t2"><failure message="x"/></testcase><testcase classname="m" name="t3"><failure message="x"/></testcase><testcase classname="m" name="t4"><failure message="x"/></testcase></testsuite>"#;
const SOLO_PASS_FOUR: &str = r#"<testsuite tests="4" failures="0" errors="0"><testcase classname="m" name="t1"/><testcase classname="m" name="t2"/><testcase classname="m" name="t3"/><testcase classname="m" name="t4"/></testsuite>"#;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// Temp repo with the gate and rerun fixtures; `solo` selects the rerun
/// JUnit the `rojo` template copies over the gate one.
fn repo(
    gate_xml: &str,
    solo_xml: Option<&str>,
    with_rojo: bool,
) -> (tempfile::TempDir, tempfile::TempDir, String) {
    let project = tempfile::tempdir().unwrap();
    let gestion = tempfile::tempdir().unwrap();
    let p = project.path();
    git(p, &["init", "-q", "-b", "main"]);
    git(p, &["config", "user.email", "t@t"]);
    git(p, &["config", "user.name", "t"]);
    std::fs::create_dir_all(p.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(p.join("fx")).unwrap();
    let rojo = if with_rojo {
        "rojo = \": {tests} && mkdir -p r && cp fx/solo.xml r/a.xml && grep -q '<failure' r/a.xml && exit 1; exit 0\"\n"
    } else {
        ""
    };
    let config = format!(
        "gate_entrega = \"mkdir -p r && cp fx/gate.xml r/a.xml && exit 1\"\n\
         gate = \"mkdir -p r && cp fx/gate.xml r/a.xml && exit 1\"\n\
         junit = \"r/a.xml\"\n\
         tests_glob = \"fx/tests/**/test_*.py\"\n\
         {rojo}"
    );
    std::fs::write(p.join(".agent-relay/proyecto.toml"), config).unwrap();
    relay_gate::arbol_generado::escribir_vigente(p).unwrap();
    std::fs::write(p.join("fx/gate.xml"), gate_xml).unwrap();
    if let Some(solo) = solo_xml {
        std::fs::write(p.join("fx/solo.xml"), solo).unwrap();
    }
    git(p, &["add", "."]);
    git(p, &["commit", "-q", "-m", "base"]);
    let head = git(p, &["rev-parse", "HEAD"]);
    (project, gestion, head)
}

fn run_deliver(project: &Path, gestion: &Path, head: &str) -> relay_gate::delivery::Report {
    let req = Request {
        project: project.to_path_buf(),
        gestion: gestion.to_path_buf(),
        head: head.to_string(),
        class: "mejora".to_string(),
        sha_dev: Some(head.to_string()),
        ..Request::default()
    };
    deliver(&req, &GitCli, project).unwrap()
}

fn run_full(root: &Path, gestion: &Path, head: &str) -> relay_gate::delivery::Report {
    let req = FullRequest {
        project: root.join("app"),
        gestion: gestion.to_path_buf(),
        head: head.to_string(),
        stage: Some("entrega".to_string()),
        class: "mejora".to_string(),
        ..FullRequest::default()
    };
    full(&req, &GitCli, root).unwrap()
}

fn book(gestion: &Path) -> Vec<Value> {
    std::fs::read_to_string(book_path(gestion))
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

/// A full-gate project dir inside its own temp root (the warm tree lives
/// next to it): same layout as `full_repo.rs`.
fn full_repo(gate_xml: &str, solo_xml: &str) -> (tempfile::TempDir, tempfile::TempDir, String) {
    let root = tempfile::tempdir().unwrap();
    let gestion = tempfile::tempdir().unwrap();
    let p = root.path().join("app");
    std::fs::create_dir_all(p.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(p.join("fx")).unwrap();
    git(&p, &["init", "-q", "-b", "main"]);
    git(&p, &["config", "user.email", "t@t"]);
    git(&p, &["config", "user.name", "t"]);
    let config = "gate = \"mkdir -p r && cp fx/gate.xml r/a.xml && exit 1\"\n\
         junit = \"r/a.xml\"\n\
         tests_glob = \"fx/tests/**/test_*.py\"\n\
         rojo = \": {tests} && mkdir -p r && cp fx/solo.xml r/a.xml && grep -q '<failure' r/a.xml && exit 1; exit 0\"\n";
    std::fs::write(p.join(".agent-relay/proyecto.toml"), config).unwrap();
    relay_gate::arbol_generado::escribir_vigente(&p).unwrap();
    std::fs::write(p.join("fx/gate.xml"), gate_xml).unwrap();
    std::fs::write(p.join("fx/solo.xml"), solo_xml).unwrap();
    git(&p, &["add", "."]);
    git(&p, &["commit", "-q", "-m", "base"]);
    let head = git(&p, &["rev-parse", "HEAD"]);
    (root, gestion, head)
}

#[test]
fn pass_alone_marks_environment_and_completes_the_delivery() {
    let (p, g, head) = repo(FAIL_ONE, Some(SOLO_PASS_ONE), true);
    let report = run_deliver(p.path(), g.path(), &head);
    assert_eq!(report.outcome, Outcome::Ok, "{:?}", report.outcome);
    assert!(
        report.output.contains("[alone] re-ran 1 test alone"),
        "{}",
        report.output
    );
    let row = &book(g.path())[0];
    assert_eq!(row["resultado"], "ok-incremental");
    assert_eq!(row["fallos"], serde_json::json!(["m > roto"]));
    assert_eq!(
        row["motivo"],
        serde_json::json!("environment-dependent: m > roto")
    );
    assert!(row.get("ambiente_s").and_then(Value::as_f64).is_some());
    assert!(
        row["avisos"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a.as_str().unwrap_or("").contains("not a PR regression")),
        "{row}"
    );
    assert!(
        Path::new(row["log"].as_str().unwrap()).is_file(),
        "an environment row cites its log like a red one"
    );
    let listed = std::fs::read_to_string(row["fallos_txt"].as_str().unwrap()).unwrap();
    assert_eq!(listed, "m > roto\n");
}

#[test]
fn environment_rows_are_green_and_harvestable() {
    let (p, g, head) = repo(FAIL_ONE, Some(SOLO_PASS_ONE), true);
    run_deliver(p.path(), g.path(), &head);
    let row = book(g.path())[0].as_object().unwrap().clone();
    assert!(green(&row), "an environment-only row is a green verdict");
    assert_eq!(
        veredicto_cosechable(&Value::Object(row)).map(|(estado, _)| estado),
        Some("ok".to_string()),
        "the queue harvests the green row with its motive as detail"
    );
}

#[test]
fn repeat_alone_stays_red_with_todays_detail() {
    let (p, g, head) = repo(FAIL_ONE, Some(SOLO_FAIL_ONE), true);
    let report = run_deliver(p.path(), g.path(), &head);
    let Outcome::Red { failures, detail } = report.outcome else {
        panic!("expected red: {:?}", report.outcome);
    };
    assert_eq!(failures, vec!["m > roto"]);
    // Today's attribution path, without the rerun configured: same detail.
    let (plain, plain_gestion, plain_head) = repo(FAIL_ONE, None, false);
    let plain_report = run_deliver(plain.path(), plain_gestion.path(), &plain_head);
    let Outcome::Red {
        detail: plain_detail,
        ..
    } = plain_report.outcome
    else {
        panic!("expected red: {:?}", plain_report.outcome);
    };
    assert_eq!(detail, plain_detail, "a repeating red keeps today's detail");
    let row = &book(g.path())[0];
    assert_eq!(row["resultado"], "rojo");
    assert_eq!(row["fallos"], serde_json::json!(["m > roto"]));
}

#[test]
fn without_a_rojo_command_the_red_is_untouched() {
    let (p, g, head) = repo(FAIL_ONE, Some(SOLO_PASS_ONE), false);
    let report = run_deliver(p.path(), g.path(), &head);
    assert!(
        matches!(report.outcome, Outcome::Red { .. }),
        "{:?}",
        report.outcome
    );
    assert!(
        !report.output.contains("[alone]"),
        "no rerun ran, nothing to report: {}",
        report.output
    );
    let row = &book(g.path())[0];
    assert_eq!(row["resultado"], "rojo");
    assert!(row.get("ambiente_s").is_none());
}

#[test]
fn a_rerun_without_results_keeps_the_red_with_a_note() {
    // The `rojo` template writes no JUnit: the rerun is inconclusive.
    let project = tempfile::tempdir().unwrap();
    let gestion = tempfile::tempdir().unwrap();
    let p = project.path();
    git(p, &["init", "-q", "-b", "main"]);
    git(p, &["config", "user.email", "t@t"]);
    git(p, &["config", "user.name", "t"]);
    std::fs::create_dir_all(p.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(p.join("fx")).unwrap();
    std::fs::write(
        p.join(".agent-relay/proyecto.toml"),
        "gate_entrega = \"mkdir -p r && cp fx/gate.xml r/a.xml && exit 1\"\n\
         junit = \"r/a.xml\"\n\
         tests_glob = \"fx/tests/**/test_*.py\"\n\
         rojo = \": {tests} && exit 0\"\n",
    )
    .unwrap();
    relay_gate::arbol_generado::escribir_vigente(p).unwrap();
    std::fs::write(p.join("fx/gate.xml"), FAIL_ONE).unwrap();
    git(p, &["add", "."]);
    git(p, &["commit", "-q", "-m", "base"]);
    let head = git(p, &["rev-parse", "HEAD"]);
    let report = run_deliver(p, gestion.path(), &head);
    let Outcome::Red { failures, .. } = report.outcome else {
        panic!("expected red: {:?}", report.outcome);
    };
    assert_eq!(failures, vec!["m > roto"]);
    assert!(
        report
            .output
            .contains("[alone] re-ran the failed tests alone: inconclusive"),
        "{}",
        report.output
    );
    let row = &book(gestion.path())[0];
    assert_eq!(row["resultado"], "rojo");
    assert!(row.get("ambiente_s").and_then(Value::as_f64).is_some());
}

#[test]
fn mixed_rerun_keeps_only_the_repeating_red() {
    let (p, g, head) = repo(FAIL_TWO, Some(SOLO_MIXED), true);
    let report = run_deliver(p.path(), g.path(), &head);
    let Outcome::Red { failures, detail } = report.outcome else {
        panic!("expected red: {:?}", report.outcome);
    };
    assert_eq!(failures, vec!["m > solid"]);
    assert!(detail.contains("m > solid"), "{detail}");
    assert!(!detail.contains("flaky"), "{detail}");
    let row = &book(g.path())[0];
    assert_eq!(row["fallos"], serde_json::json!(["m > solid"]));
    assert!(
        row["avisos"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a.as_str().unwrap_or("").contains("m > flaky")),
        "{row}"
    );
}

#[test]
fn failures_past_the_rerun_bound_stay_red() {
    let (p, g, head) = repo(FAIL_FOUR, Some(SOLO_PASS_FOUR), true);
    let report = run_deliver(p.path(), g.path(), &head);
    let Outcome::Red { failures, .. } = report.outcome else {
        panic!("expected red: {:?}", report.outcome);
    };
    // Only three are re-run; the untested fourth stays red (fail-closed).
    assert_eq!(failures, vec!["m > t4"]);
    let row = &book(g.path())[0];
    assert!(
        row["avisos"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a.as_str().unwrap_or("").contains("m > t1")),
        "{row}"
    );
}

#[test]
fn environment_only_full_gate_is_green_and_cached() {
    let (r, g, head) = full_repo(FAIL_ONE, SOLO_PASS_ONE);
    let report = run_full(r.path(), g.path(), &head);
    assert_eq!(report.outcome, Outcome::Ok, "{:?}", report.outcome);
    let rows = book(g.path());
    assert_eq!(rows[0]["resultado"], "ok");
    assert_eq!(rows[0]["fallos"], serde_json::json!(["m > roto"]));
    assert!(
        rows[0]["motivo"]
            .as_str()
            .is_some_and(|m| m.starts_with("environment-dependent: ")),
        "{}",
        rows[0]
    );
    assert!(green(rows[0].as_object().unwrap()));
    // The merge gate runs `full()`: the same rerun settles it there, so a
    // second run over the proven tree serves the green cache.
    run_full(r.path(), g.path(), &head);
    let rows = book(g.path());
    assert_eq!(
        rows[1]["resultado"], "cache",
        "a proven tree serves its cached green"
    );
}

#[test]
fn full_gate_repeat_stays_red() {
    let (r, g, head) = full_repo(FAIL_ONE, SOLO_FAIL_ONE);
    let report = run_full(r.path(), g.path(), &head);
    let Outcome::Red { failures, .. } = report.outcome else {
        panic!("expected red: {:?}", report.outcome);
    };
    assert_eq!(failures, vec!["m > roto"]);
    assert_eq!(book(g.path())[0]["resultado"], "rojo");
}
