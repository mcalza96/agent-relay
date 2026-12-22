//! `deliver` over a real temporary repo (GATE-DELIVER-NATIVE).
//!
//! Replaces the Python unit tests of `_gate_incremental`/`_gate_entrega`
//! that drove fake git and fake runs: verdict per JUnit, fail-fast phases,
//! no results, missing `junit`, missing `gate_entrega`, GATE_BASE/GATE_HEAD.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_gate::delivery::{bare_gate_var, deliver, Outcome, Request, BARE_GATE_VAR, NO_JUNIT};
use relay_git::arbol::GitCli;
use serde_json::Value;
use std::path::Path;

const PASS: &str = r#"<testsuite tests="2" failures="0" errors="0"><testcase classname="m" name="a"/><testcase classname="m" name="b"/></testsuite>"#;
const FAIL: &str = r#"<testsuite tests="1" failures="1" errors="0"><testcase classname="m" name="roto"><failure message="x"/></testcase></testsuite>"#;
const EMPTY: &str = r#"<testsuite tests="0" failures="0" errors="0"></testsuite>"#;

use relay_core::testkit::git::run as git;

/// Repo with `config` as `.agent-relay/proyecto.toml` and the JUnit fixtures.
fn repo(config: &str) -> (tempfile::TempDir, tempfile::TempDir, String) {
    let project = tempfile::tempdir().unwrap();
    let gestion = tempfile::tempdir().unwrap();
    let p = project.path();
    git(p, &["init", "-q", "-b", "main"]);
    git(p, &["config", "user.email", "t@t"]);
    git(p, &["config", "user.name", "t"]);
    std::fs::create_dir_all(p.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(p.join("fx")).unwrap();
    std::fs::write(p.join(".agent-relay/proyecto.toml"), config).unwrap();
    relay_gate::arbol_generado::escribir_vigente(p).unwrap();
    std::fs::write(p.join("fx/pass.xml"), PASS).unwrap();
    std::fs::write(p.join("fx/fail.xml"), FAIL).unwrap();
    std::fs::write(p.join("fx/empty.xml"), EMPTY).unwrap();
    git(p, &["add", "."]);
    git(p, &["commit", "-q", "-m", "base"]);
    let head = git(p, &["rev-parse", "HEAD"]);
    (project, gestion, head)
}

fn run(project: &Path, gestion: &Path, head: &str) -> relay_gate::delivery::Report {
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

fn book(gestion: &Path) -> Vec<Value> {
    relay_log::gate::rows_for(gestion)
}

#[test]
fn two_green_junits_merge_into_one_green_row() {
    let (p, g, head) = repo(
        "gate_entrega = [\"mkdir -p r && cp fx/pass.xml r/a.xml\", \"cp fx/pass.xml r/b.xml\"]\n\
         junit = [\"r/a.xml\", \"r/b.xml\"]\n",
    );
    let report = run(p.path(), g.path(), &head);
    assert_eq!(report.outcome, Outcome::Ok);
    let rows = book(g.path());
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["resultado"], "ok-incremental");
    assert_eq!(rows[0]["tests"]["corridos"], 4);
    assert_eq!(rows[0]["etapa"], "entrega");
    assert!(rows[0].get("log").is_none(), "a green row cites no log");
}

#[test]
fn a_failing_junit_is_red_names_the_test_and_cites_log_and_failures() {
    let (p, g, head) =
        repo("gate_entrega = \"mkdir -p r && cp fx/fail.xml r/a.xml\"\njunit = \"r/a.xml\"\n");
    let report = run(p.path(), g.path(), &head);
    let Outcome::Red { failures, detail } = report.outcome else {
        panic!("expected red: {:?}", report.outcome);
    };
    assert_eq!(failures, vec!["m > roto"]);
    assert!(detail.contains("m > roto"), "{detail}");
    let row = &book(g.path())[0];
    assert_eq!(row["resultado"], "rojo");
    let listed = std::fs::read_to_string(row["fallos_txt"].as_str().unwrap()).unwrap();
    assert_eq!(listed, "m > roto\n");
}

#[test]
fn a_red_first_phase_skips_the_second_and_names_it() {
    let (p, g, head) = repo(
        "gate_entrega = [\"mkdir -p r && cp fx/fail.xml r/a.xml && exit 1\", \"cp fx/pass.xml r/b.xml\"]\n\
         junit = [\"r/a.xml\", \"r/b.xml\"]\n",
    );
    let report = run(p.path(), g.path(), &head);
    assert!(matches!(report.outcome, Outcome::Red { .. }));
    assert!(report.output.contains("[fase-roja] mkdir -p r"));
    assert_eq!(
        book(g.path())[0]["tests"]["corridos"],
        1,
        "the second phase never ran"
    );
}

#[test]
fn no_junit_written_is_no_results_not_red() {
    let (p, g, head) = repo("gate_entrega = \"true\"\njunit = \"r/a.xml\"\n");
    let report = run(p.path(), g.path(), &head);
    assert!(matches!(report.outcome, Outcome::NoResults { .. }));
    assert_eq!(book(g.path())[0]["motivo"], "sin-resultados");
}

#[test]
fn an_empty_selection_that_exits_zero_is_green_not_retried() {
    // `vitest related` with no test for the diff writes an empty JUnit and
    // exits 0: the same tree always gives the same answer, so it is no
    // infrastructure retry; the full suite decides at merge.
    let (p, g, head) =
        repo("gate_entrega = \"mkdir -p r && cp fx/empty.xml r/a.xml\"\njunit = \"r/a.xml\"\n");
    let report = run(p.path(), g.path(), &head);
    assert_eq!(report.outcome, Outcome::Ok);
    let row = &book(g.path())[0];
    assert_eq!(row["resultado"], "ok-incremental");
    assert_eq!(row["motivo"], "seleccion-vacia");
}

#[test]
fn an_empty_junit_with_a_red_exit_is_still_red() {
    let (p, g, head) = repo(
        "gate_entrega = \"mkdir -p r && cp fx/empty.xml r/a.xml && exit 1\"\njunit = \"r/a.xml\"\n",
    );
    let report = run(p.path(), g.path(), &head);
    assert!(
        matches!(report.outcome, Outcome::Red { .. }),
        "{:?}",
        report.outcome
    );
}

#[test]
fn a_phase_that_exits_red_before_any_result_is_red_not_no_results() {
    // A build that does not compile writes no JUnit; retrying the same tree
    // reds again, so it is the tree's verdict, not infrastructure (#1418:
    // three merge turns on one compile error).
    let (p, g, head) = repo(
        "gate_entrega = \"echo 'error: could not compile' && exit 101\"\njunit = \"r/a.xml\"\n",
    );
    let report = run(p.path(), g.path(), &head);
    match &report.outcome {
        Outcome::Red { detail, .. } => assert!(detail.contains("código 101"), "{detail}"),
        otro => panic!("expected red, got {otro:?}"),
    }
    assert_ne!(book(g.path())[0]["motivo"], "sin-resultados");
}

#[test]
fn a_declared_command_without_junit_is_an_error_and_says_what_to_declare() {
    let (p, g, head) = repo("gate_entrega = \"true\"\n");
    let req = Request {
        project: p.path().to_path_buf(),
        gestion: g.path().to_path_buf(),
        head,
        ..Request::default()
    };
    let err = deliver(&req, &GitCli, p.path()).unwrap_err().to_string();
    assert!(err.contains(NO_JUNIT), "{err}");
    assert!(
        relay_log::gate::rows_for(g.path()).is_empty(),
        "a configuration error records nothing"
    );
}

#[test]
fn without_gate_entrega_nothing_runs_and_the_row_says_so() {
    let (p, g, head) = repo("gate = \"exit 1\"\n");
    let report = run(p.path(), g.path(), &head);
    assert_eq!(report.outcome, Outcome::Ok);
    let row = &book(g.path())[0];
    assert_eq!(row["motivo"], "sin gate_entrega");
    assert_eq!(row["resultado"], "ok");
}

#[test]
fn gate_base_and_head_reach_the_command() {
    let (p, g, head) = repo(
        "gate_entrega = \"mkdir -p r && cp fx/pass.xml r/a.xml && echo base=$GATE_BASE head=$GATE_HEAD\"\n\
         junit = \"r/a.xml\"\n",
    );
    let req = Request {
        project: p.path().to_path_buf(),
        gestion: g.path().to_path_buf(),
        head: head.clone(),
        gate_base: Some("b4se".to_string()),
        ..Request::default()
    };
    let report = deliver(&req, &GitCli, p.path()).unwrap();
    assert!(
        report.output.contains(&format!("head={head}")),
        "{}",
        report.output
    );
    assert!(report.output.contains("base=b4se"), "{}", report.output);
}

// ENTREGA-CHEQUEO-WINDOWS: GATE_BASE/GATE_HEAD reach the guarded windows
// phase of a delivery, so a docs-only diff skips it and a platform-marked
// `.rs` diff runs it. Without the pair the guard would fail closed and
// run on every delivery.
#[cfg(unix)]
#[test]
fn delivery_windows_guard_uses_gate_env_to_skip_or_run() {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/gate-fases.sh");
    let config = format!(
        "gate_entrega = [\"if bash {} windows; then echo WINDOWS-RAN; fi\", \"mkdir -p r && cp fx/pass.xml r/a.xml\"]\njunit = \"r/a.xml\"\n",
        script.display()
    );

    // Docs-only diff over the base: the guard skips the windows phase.
    let (p, g, base) = repo(&config);
    let dir = p.path();
    std::fs::write(dir.join("docs.md"), "docs\n").unwrap();
    git(dir, &["add", "."]);
    git(dir, &["commit", "-q", "-m", "docs only"]);
    let head = git(dir, &["rev-parse", "HEAD"]);
    let req = Request {
        project: dir.to_path_buf(),
        gestion: g.path().to_path_buf(),
        head: head.clone(),
        gate_base: Some(base.clone()),
        ..Request::default()
    };
    let report = deliver(&req, &GitCli, dir).unwrap();
    assert_eq!(report.outcome, Outcome::Ok, "{}", report.output);
    assert!(
        !report.output.contains("WINDOWS-RAN"),
        "docs-only delivery skips the windows phase: {}",
        report.output
    );

    // A platform-marked `.rs` diff over the base: the guard runs it.
    let (p, g, base) = repo(&config);
    let dir = p.path();
    std::fs::create_dir_all(dir.join("crates/demo")).unwrap();
    std::fs::write(
        dir.join("crates/demo/lib.rs"),
        "#[cfg(unix)]\npub fn x() {}\n",
    )
    .unwrap();
    git(dir, &["add", "."]);
    git(dir, &["commit", "-q", "-m", "marked rs"]);
    let head = git(dir, &["rev-parse", "HEAD"]);
    let req = Request {
        project: dir.to_path_buf(),
        gestion: g.path().to_path_buf(),
        head: head.clone(),
        gate_base: Some(base.clone()),
        ..Request::default()
    };
    let report = deliver(&req, &GitCli, dir).unwrap();
    assert_eq!(report.outcome, Outcome::Ok, "{}", report.output);
    assert!(
        report.output.contains("WINDOWS-RAN"),
        "platform-marked delivery runs the windows phase: {}",
        report.output
    );
}

/// GATE-ENTREGA-SOBRE-MAIN: a tip behind `origin/main` is tested merged over
/// it, so a red the newer main brings shows at delivery, not at merge.
#[test]
fn stale_tip_runs_over_its_fusion_with_main() {
    let (p, g, base) = repo(
        "gate_entrega = \"mkdir -p r && if [ -f main.txt ]; then cp fx/fail.xml r/a.xml; else cp fx/pass.xml r/a.xml; fi\"\n\
         junit = \"r/a.xml\"\n",
    );
    let dir = p.path();
    git(dir, &["checkout", "-q", "-b", "dev"]);
    std::fs::write(dir.join("dev.txt"), "dev").unwrap();
    git(dir, &["add", "."]);
    git(dir, &["commit", "-q", "-m", "dev"]);
    let tip = git(dir, &["rev-parse", "HEAD"]);
    git(dir, &["checkout", "-q", "main"]);
    std::fs::write(dir.join("main.txt"), "main").unwrap();
    git(dir, &["add", "."]);
    git(dir, &["commit", "-q", "-m", "main"]);
    let main = git(dir, &["rev-parse", "HEAD"]);
    git(dir, &["update-ref", "refs/remotes/origin/main", &main]);
    assert_ne!(base, main);
    let report = run(dir, g.path(), &tip);
    assert!(
        !matches!(report.outcome, Outcome::Ok),
        "{:?}",
        report.outcome
    );
    assert_eq!(report.row["sha"], Value::from(tip.clone()));
    // `tree` keeps meaning the tip's own tree (other readers look rows
    // up by it); `fusion_tree` carries the tree actually proven
    // (FLAKY-ARBOL-PROBADO).
    assert_eq!(
        report.row["tree"],
        Value::from(git(dir, &["rev-parse", &format!("{tip}^{{tree}}")]))
    );
    let fusion = report.row["fusion"].as_str().unwrap().to_string();
    assert_eq!(git(dir, &["rev-parse", &format!("{fusion}^1")]), main);
    assert_eq!(git(dir, &["rev-parse", &format!("{fusion}^2")]), tip);
    assert_eq!(
        report.row["fusion_tree"],
        Value::from(git(dir, &["rev-parse", &format!("{fusion}^{{tree}}")]))
    );
}

/// A tip that already contains main is tested alone, with no fusion.
#[test]
fn tip_up_to_date_with_main_runs_alone() {
    let (p, g, head) =
        repo("gate_entrega = \"mkdir -p r && cp fx/pass.xml r/a.xml\"\njunit = \"r/a.xml\"\n");
    git(p.path(), &["update-ref", "refs/remotes/origin/main", &head]);
    let report = run(p.path(), g.path(), &head);
    assert!(
        matches!(report.outcome, Outcome::Ok),
        "{:?}",
        report.outcome
    );
    assert!(report.row.get("fusion").is_none());
    assert!(report.row.get("fusion_tree").is_none());
}

#[test]
fn a_bare_gate_var_is_a_named_configuration_error() {
    let (p, g, head) =
        repo("gate_entrega = \"git diff --name-only GATE_BASE..GATE_HEAD\"\njunit = \"r/a.xml\"\n");
    let req = Request {
        project: p.path().to_path_buf(),
        gestion: g.path().to_path_buf(),
        head,
        ..Request::default()
    };
    let err = deliver(&req, &GitCli, p.path()).unwrap_err().to_string();
    assert!(err.contains(BARE_GATE_VAR), "{err}");
    assert!(
        relay_log::gate::rows_for(g.path()).is_empty(),
        "nothing ran, nothing recorded"
    );
}

#[test]
fn gate_vars_read_as_variables_pass() {
    assert_eq!(bare_gate_var("git diff $GATE_BASE..$GATE_HEAD"), None);
    assert_eq!(
        bare_gate_var(r#"git diff "${GATE_BASE}" "$GATE_HEAD""#),
        None
    );
    assert_eq!(bare_gate_var("echo MY_GATE_BASE_X"), None);
    assert_eq!(
        bare_gate_var("git diff GATE_BASE..$GATE_HEAD"),
        Some("GATE_BASE")
    );
    assert_eq!(
        bare_gate_var("git diff $GATE_BASE..GATE_HEAD"),
        Some("GATE_HEAD")
    );
}

#[test]
fn the_gate_presets_read_the_vars() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/gate");
    for entry in std::fs::read_dir(&root).unwrap() {
        let path = entry.unwrap().path();
        let text = std::fs::read_to_string(&path).unwrap();
        let table: toml::Table = text.parse().unwrap();
        if let Some(cmd) = table.get("gate_entrega").and_then(|v| v.as_str()) {
            assert_eq!(bare_gate_var(cmd), None, "{}", path.display());
        }
    }
}

/// Repo with `config`, `unidades` crates and `tocados` of them changed since
/// the base commit: the delivery selection measures `GATE_BASE..GATE_HEAD`.
fn repo_unidades(
    config: &str,
    unidades: usize,
    tocados: usize,
) -> (tempfile::TempDir, tempfile::TempDir, String, String) {
    let project = tempfile::tempdir().unwrap();
    let gestion = tempfile::tempdir().unwrap();
    let p = project.path();
    git(p, &["init", "-q", "-b", "main"]);
    git(p, &["config", "user.email", "t@t"]);
    git(p, &["config", "user.name", "t"]);
    std::fs::create_dir_all(p.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(p.join("fx")).unwrap();
    std::fs::write(p.join(".agent-relay/proyecto.toml"), config).unwrap();
    relay_gate::arbol_generado::escribir_vigente(p).unwrap();
    std::fs::write(p.join("fx/pass.xml"), PASS).unwrap();
    for i in 0..unidades {
        let d = p.join(format!("crates/u{i}"));
        std::fs::create_dir_all(d.join("src")).unwrap();
        std::fs::write(
            d.join("Cargo.toml"),
            format!("[package]\nname = \"u{i}\"\n"),
        )
        .unwrap();
        std::fs::write(d.join("src/lib.rs"), "").unwrap();
    }
    git(p, &["add", "."]);
    git(p, &["commit", "-q", "-m", "base"]);
    let base = git(p, &["rev-parse", "HEAD"]);
    for i in 0..tocados {
        std::fs::write(p.join(format!("crates/u{i}/src/lib.rs")), "// x\n").unwrap();
    }
    git(p, &["add", "."]);
    git(p, &["commit", "-q", "-m", "head"]);
    let head = git(p, &["rev-parse", "HEAD"]);
    (project, gestion, base, head)
}

fn run_desde(
    project: &Path,
    gestion: &Path,
    head: &str,
    base: &str,
) -> relay_gate::delivery::Report {
    let req = Request {
        project: project.to_path_buf(),
        gestion: gestion.to_path_buf(),
        head: head.to_string(),
        gate_base: Some(base.to_string()),
        class: "mejora".to_string(),
        sha_dev: Some(head.to_string()),
        ..Request::default()
    };
    deliver(&req, &GitCli, project).unwrap()
}

/// A `gate_entrega` whose selection phase only echoes what it got, so the
/// output says whether it ran and with which selectors.
fn config_unidades(amplia: Option<&str>) -> String {
    let mut c = String::from(
        "gate_entrega = [\"mkdir -p r && cp fx/pass.xml r/a.xml\", \"echo SEL={seleccion}\"]\n\
         junit = \"r/a.xml\"\n\
         [seleccion]\n\
         unidades = \"crates\"\n\
         grafo = \"cargo\"\n\
         por_unidad = \"-p {unidad}\"\n\
         todas = \"--workspace\"\n",
    );
    if let Some(a) = amplia {
        c.push_str(a);
        c.push('\n');
    }
    c
}

// ENTREGA-SIN-SUITE-AMPLIA: a selection that reaches `amplia` leaves the
// delivery with its quick phase and the row says why; the merge owns the
// full suite.
#[test]
fn a_broad_selection_skips_the_seleccion_phase_and_says_why() {
    let (p, g, base, head) = repo_unidades(&config_unidades(Some("amplia = 0.8")), 10, 9);
    let report = run_desde(p.path(), g.path(), &head, &base);
    assert!(
        matches!(report.outcome, Outcome::Ok),
        "{:?}",
        report.outcome
    );
    assert!(
        !report.output.contains("SEL="),
        "la fase con {{seleccion}} no corre: {}",
        report.output
    );
    assert_eq!(
        book(g.path())[0]["motivo"],
        "seleccion-amplia: 9 de 10 unidades"
    );
}

#[test]
fn every_unit_with_amplia_is_broad_too() {
    let (p, g, base, head) = repo_unidades(&config_unidades(Some("amplia = 0.8")), 10, 10);
    let report = run_desde(p.path(), g.path(), &head, &base);
    assert!(!report.output.contains("SEL="), "{}", report.output);
    assert_eq!(
        book(g.path())[0]["motivo"],
        "seleccion-amplia: 10 de 10 unidades"
    );
}

#[test]
fn a_narrow_selection_still_runs_the_phase_per_unit() {
    let (p, g, base, head) = repo_unidades(&config_unidades(Some("amplia = 0.8")), 10, 2);
    let report = run_desde(p.path(), g.path(), &head, &base);
    assert!(
        report.output.contains("SEL=-p u0 -p u1"),
        "{}",
        report.output
    );
    assert!(book(g.path())[0].get("motivo").is_none());
}

#[test]
fn without_amplia_every_unit_runs_the_workspace_as_today() {
    let (p, g, base, head) = repo_unidades(&config_unidades(None), 10, 10);
    let report = run_desde(p.path(), g.path(), &head, &base);
    assert!(
        report.output.contains("SEL=--workspace"),
        "{}",
        report.output
    );
    assert!(book(g.path())[0].get("motivo").is_none());
}
