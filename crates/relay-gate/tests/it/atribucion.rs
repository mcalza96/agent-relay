//! Red attribution (`atribucion`) pure rules and a run over a real repo.
//! Replaces the Python tests of `runner.tests_del_detalle`, `selectores`,
//! `_clave` and `atribuir_rojo`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_gate::atribucion::{
    atribuir_rojo, clave, selectores, tests_del_detalle, Pedido, MAIN_ROJO, NO_CONCLUYENTE, PR_ROJO,
};
use relay_gate::tree::State;
use relay_git::arbol::GitCli;
use std::path::Path;
use std::process::Command;

const ROJO: &str = r#"<testsuite tests="1" failures="1"><testcase classname="test_x.T" name="test_a"><failure message="x"/></testcase></testsuite>"#;
const VERDE: &str = r#"<testsuite tests="1" failures="0"><testcase classname="test_x.T" name="test_a"/></testsuite>"#;

fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn repo(resultado: &str) -> (tempfile::TempDir, tempfile::TempDir, String) {
    let root = tempfile::tempdir().unwrap();
    let gestion = tempfile::tempdir().unwrap();
    let p = root.path().join("app");
    std::fs::create_dir_all(p.join("fx")).unwrap();
    git(&p, &["init", "-q", "-b", "main"]);
    git(&p, &["config", "user.email", "t@t"]);
    git(&p, &["config", "user.name", "t"]);
    std::fs::write(p.join("fx/r.xml"), resultado).unwrap();
    git(&p, &["add", "."]);
    git(&p, &["commit", "-q", "-m", "base"]);
    let head = git(&p, &["rev-parse", "HEAD"]);
    (root, gestion, head)
}

fn pedido(root: &Path, gestion: &Path, base: &str, rojo: Option<&str>) -> Pedido {
    Pedido {
        project: root.join("app"),
        gestion: gestion.to_path_buf(),
        tool: root.join("app"),
        base: base.to_string(),
        tests: vec!["integration.cli.test_x.T.test_a".to_string()],
        rojo: rojo.map(str::to_string),
        tests_glob: "scripts/tests/**/test_*.py".to_string(),
        junit: vec!["out/r.xml".to_string()],
        state: State::default(),
        timeout_s: 60.0,
        disco: Default::default(),
    }
}

const PLANTILLA: &str = "test -n '{tests}' && mkdir -p out && cp fx/r.xml out/r.xml && grep -q '<failure' out/r.xml && exit 1; exit 0";

#[test]
fn the_notice_names_at_most_three_tests_as_selectors() {
    let d = "rojo · tests fallidos: a.B > t1, a.B > t2, c.D > t3, e.F > t4";
    assert_eq!(tests_del_detalle(d), vec!["a.B.t1", "a.B.t2", "c.D.t3"]);
    assert!(tests_del_detalle("rojo sin lista").is_empty());
}

#[test]
fn selectors_keep_a_path_classname_with_its_dots() {
    let s = selectores(
        "tests/**/*.test.ts",
        &["tests/capas.test.ts > ARQ-02 capas > aisla por archivo".to_string()],
    );
    assert_eq!(s, vec!["tests/capas.test.ts"]);
}

#[test]
fn selectors_keep_resolving_dotted_python_names_as_before() {
    let s = selectores(
        "scripts/tests/**/test_*.py",
        &["tests.test_x.Clase.test".to_string()],
    );
    assert_eq!(s, vec!["scripts/tests/**/tests/test_x.py"]);
}

#[test]
fn a_missing_file_is_inconclusive_naming_the_filter() {
    let (r, g, head) = repo(ROJO);
    let mut p = pedido(r.path(), g.path(), &head, Some(PLANTILLA));
    p.tests_glob = "tests/**/*.test.ts".to_string();
    p.tests = vec!["tests/fantasma.test.ts > Algo > caso".to_string()];
    let (v, d) = atribuir_rojo(&p, &GitCli);
    assert_eq!(v, NO_CONCLUYENTE);
    assert!(d.contains("tests/fantasma.test.ts"), "{d}");
}

#[test]
fn selectors_are_files_under_the_glob_root_with_its_extension() {
    let s = selectores(
        "scripts/tests/**/test_*.py",
        &[
            "integration.gate.test_x.Clase.test_y".to_string(),
            "suelto".to_string(),
        ],
    );
    assert_eq!(
        s,
        vec![
            "scripts/tests/**/integration/gate/test_x.py",
            "scripts/tests/**/suelto.py"
        ]
    );
}

#[test]
fn the_key_drops_package_and_subtest() {
    assert_eq!(
        clave("integration.cli.test_x.T > t (cmd='x')"),
        "test_x.T.t"
    );
    assert_eq!(clave("test_x.T.t"), "test_x.T.t");
}

#[test]
fn red_on_the_base_is_main_red_and_green_is_the_prs() {
    let (r, g, head) = repo(ROJO);
    let (v, d) = atribuir_rojo(&pedido(r.path(), g.path(), &head, Some(PLANTILLA)), &GitCli);
    assert_eq!((v.as_str(), d.as_str()), (MAIN_ROJO, "test_x.T.test_a"));
    let (r, g, head) = repo(VERDE);
    let (v, _) = atribuir_rojo(&pedido(r.path(), g.path(), &head, Some(PLANTILLA)), &GitCli);
    assert_eq!(v, PR_ROJO);
}

#[test]
fn no_template_or_no_results_does_not_conclude() {
    let (r, g, head) = repo(ROJO);
    let (v, d) = atribuir_rojo(&pedido(r.path(), g.path(), &head, None), &GitCli);
    assert_eq!(
        (v.as_str(), d.as_str()),
        (NO_CONCLUYENTE, "sin comando rojo declarado")
    );
    let (v, d) = atribuir_rojo(
        &pedido(r.path(), g.path(), &head, Some("true {tests}")),
        &GitCli,
    );
    assert_eq!(
        (v.as_str(), d.as_str()),
        (NO_CONCLUYENTE, "la corrida no dejó resultados")
    );
    let mut sin = pedido(r.path(), g.path(), &head, Some(PLANTILLA));
    sin.tests.clear();
    assert_eq!(atribuir_rojo(&sin, &GitCli).1, "sin tests en el aviso");
}

const ERROR: &str = r#"<testsuite tests="1" errors="1"><testcase classname="test_x.T" name="test_a"><error message="x"/></testcase></testsuite>"#;
const NO_CARGA: &str = r#"<testsuite tests="1" errors="1"><testcase classname="unittest.loader._FailedTest" name="otro"><error message="x"/></testcase></testsuite>"#;
const PLANTILLA_ERROR: &str =
    "test -n '{tests}' && mkdir -p out && cp fx/r.xml out/r.xml && exit 1";

#[test]
fn an_error_on_the_base_is_main_red_and_a_test_that_does_not_load_does_not_conclude() {
    let (r, g, head) = repo(ERROR);
    let (v, d) = atribuir_rojo(
        &pedido(r.path(), g.path(), &head, Some(PLANTILLA_ERROR)),
        &GitCli,
    );
    assert_eq!((v.as_str(), d.as_str()), (MAIN_ROJO, "test_x.T.test_a"));
    let (r, g, head) = repo(NO_CARGA);
    let (v, d) = atribuir_rojo(
        &pedido(r.path(), g.path(), &head, Some(PLANTILLA_ERROR)),
        &GitCli,
    );
    assert_eq!(v, NO_CONCLUYENTE, "{d}");
}
