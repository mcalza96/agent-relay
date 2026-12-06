//! `relay gate red` over real temporary repos (GATE-RED-NATIVE).
//!
//! Replaces the Python tests of `_rojo_sin_fix`/`_correr_rojo_sin_fix` and
//! their helpers (cache, lock, load legitimacy, support files, PR tests):
//! the PR's tests run on the base with only those files laid on top, any
//! language, through the declared `rojo = "<cmd> {tests}"`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_gate::delivery::book_path;
use relay_gate::red::{red, Request, RED_CACHE};
use relay_gate::tree::State;
use relay_gate::Error;
use relay_git::arbol::GitCli;
use relay_rules::red::SOLO_TESTS;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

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

/// A project whose red runner logs its argv and runs each test with `sh`.
struct Fx {
    project: tempfile::TempDir,
    gestion: tempfile::TempDir,
    base: String,
}

impl Fx {
    fn new() -> Self {
        let project = tempfile::tempdir().unwrap();
        let gestion = tempfile::tempdir().unwrap();
        let p = project.path();
        git(p, &["init", "-q", "-b", "main"]);
        git(p, &["config", "user.email", "t@t"]);
        git(p, &["config", "user.name", "t"]);
        let log = gestion.path().join("argv.log");
        let runner = format!(
            "echo \"$@\" >> '{}'\nfor t in \"$@\"; do sh \"$t\" || exit $?; done\n",
            log.display()
        );
        let mut fx = Self {
            project,
            gestion,
            base: String::new(),
        };
        fx.base = fx.commit(&[
            ("run.sh", runner.as_str()),
            ("src/f.txt", "viejo\n"),
            ("src/lib.txt", "def viejo\n"),
        ]);
        fx
    }

    fn p(&self) -> &Path {
        self.project.path()
    }

    fn commit(&self, files: &[(&str, &str)]) -> String {
        for (path, text) in files {
            let target = self.p().join(path);
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            std::fs::write(target, text).unwrap();
        }
        git(self.p(), &["add", "-A"]);
        git(self.p(), &["commit", "-q", "-m", "c"]);
        git(self.p(), &["rev-parse", "HEAD"])
    }

    fn req(&self, base: &str, head: &str) -> Request {
        Request {
            project: self.p().to_path_buf(),
            gestion: self.gestion.path().to_path_buf(),
            tool: self.p().to_path_buf(),
            base: base.to_string(),
            head: head.to_string(),
            ticket: Some("T-1".into()),
            pr: Some(7),
            exception: None,
            command: Some("sh run.sh {tests}".into()),
            renounced: false,
            tests_glob: None,
            junit: vec![],
            known_failures: None,
            state: State::default(),
            timeout_s: 60.0,
            test_max_s: 10.0,
            failures_max: 50.0,
        }
    }

    fn red(&self, req: &Request) -> Result<Option<String>, Error> {
        red(req, &GitCli)
    }

    /// Argv of every red run, one line per run.
    fn runs(&self) -> Vec<String> {
        std::fs::read_to_string(self.gestion.path().join("argv.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn rows(&self) -> Vec<Value> {
        std::fs::read_to_string(book_path(self.gestion.path()))
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn results(&self) -> Vec<String> {
        self.rows()
            .iter()
            .map(|r| r["resultado"].as_str().unwrap().to_string())
            .collect()
    }

    fn cache(&self) -> String {
        std::fs::read_to_string(self.p().join(".git").join(RED_CACHE)).unwrap_or_default()
    }
}

fn refusal(result: Result<Option<String>, Error>) -> String {
    match result {
        Err(Error::Payload(m)) => m,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

const DETECTS: &str = "grep -q nuevo src/f.txt\n";

#[test]
fn a_failing_pr_test_detects_caches_and_answers_again_without_running() {
    let fx = Fx::new();
    let head = fx.commit(&[("tests/t_f.sh", DETECTS), ("src/f.txt", "nuevo\n")]);
    assert_eq!(fx.red(&fx.req(&fx.base, &head)).unwrap(), None);
    assert_eq!(fx.runs(), vec!["tests/t_f.sh"]);
    let rows = fx.rows();
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row["etapa"], "rojo-sin-fix");
    assert_eq!(row["resultado"], "rojo");
    assert_eq!(
        (row["base"].as_str(), row["head"].as_str()),
        (Some(fx.base.as_str()), Some(head.as_str()))
    );
    assert_eq!(
        (row["ticket"].as_str(), row["pr"].as_i64()),
        (Some("T-1"), Some(7))
    );
    assert!(row["cache"].is_null());
    assert!(row.get("junit").is_none() && row.get("avisos").is_none());
    assert!(fx.cache().contains("\"veredicto\":\"detecta\""));
    // Same head, another base (main moved elsewhere): the verdict is per head.
    let other = fx.commit(&[("docs/x.md", "x\n")]);
    git(fx.p(), &["reset", "-q", "--hard", &head]);
    assert_eq!(fx.red(&fx.req(&other, &head)).unwrap(), None);
    assert_eq!(fx.runs().len(), 1, "a cached head never runs again");
    assert_eq!(fx.rows().len(), 1, "a cached answer leaves no row");
}

#[test]
fn a_new_test_on_the_same_change_runs_again() {
    let fx = Fx::new();
    let head = fx.commit(&[("tests/t_f.sh", DETECTS), ("src/f.txt", "nuevo\n")]);
    fx.red(&fx.req(&fx.base, &head)).unwrap();
    let head2 = fx.commit(&[("tests/t_f.sh", "grep -q nuevo src/f.txt && true\n")]);
    fx.red(&fx.req(&fx.base, &head2)).unwrap();
    assert_eq!(fx.runs().len(), 2);
}

#[test]
fn tests_that_pass_on_the_base_refuse_unless_the_exception_is_declared_each_time() {
    let fx = Fx::new();
    let head = fx.commit(&[("tests/t_f.sh", "true\n"), ("src/f.txt", "nuevo\n")]);
    let message = refusal(fx.red(&fx.req(&fx.base, &head)));
    assert!(
        message.contains("los tests del PR pasan sobre la base (tests/t_f.sh)"),
        "{message}"
    );
    assert!(message.contains("--sin-rojo"), "{message}");
    assert!(!message.starts_with("payload"), "{message}");
    assert_eq!(fx.results(), vec!["ok"]);
    assert!(fx.cache().is_empty(), "a refusal is not cached");
    let mut req = fx.req(&fx.base, &head);
    req.exception = Some("refactor".into());
    assert_eq!(fx.red(&req).unwrap(), Some("refactor".into()));
    assert_eq!(fx.results(), vec!["ok", "excepcion"]);
    assert_eq!(fx.rows()[1]["motivo"], "refactor");
    let message = refusal(fx.red(&fx.req(&fx.base, &head)));
    assert!(message.contains("se declara en cada registro"), "{message}");
}

#[test]
fn a_pr_without_tests_refuses_and_prose_alone_passes_without_running() {
    let fx = Fx::new();
    let head = fx.commit(&[("src/f.txt", "nuevo\n"), ("README.md", "x\n")]);
    let message = refusal(fx.red(&fx.req(&fx.base, &head)));
    assert!(
        message.contains("no agrega ni modifica tests ejecutables"),
        "{message}"
    );
    let fx = Fx::new();
    let head = fx.commit(&[("README.md", "x\n")]);
    assert_eq!(fx.red(&fx.req(&fx.base, &head)).unwrap(), None);
    assert!(fx.runs().is_empty() && fx.rows().is_empty());
}

#[test]
fn only_tests_is_the_automatic_exception_when_the_project_declares_its_tests() {
    let fx = Fx::new();
    let head = fx.commit(&[("tests/t_f.sh", "true\n")]);
    let mut req = fx.req(&fx.base, &head);
    req.tests_glob = Some("tests/*".into());
    assert_eq!(fx.red(&req).unwrap(), Some(SOLO_TESTS.to_string()));
    assert!(fx.runs().is_empty() && fx.rows().is_empty());
    // Without a declared glob it fails closed: the tests run and must detect.
    let message = refusal(fx.red(&fx.req(&fx.base, &head)));
    assert!(message.contains("pasan sobre la base"), "{message}");
    // A mixed PR still owes the red run.
    let mixed = fx.commit(&[("tests/t_f.sh", DETECTS), ("src/f.txt", "nuevo\n")]);
    let mut req = fx.req(&fx.base, &mixed);
    req.tests_glob = Some("tests/*".into());
    assert_eq!(fx.red(&req).unwrap(), None);
    assert_eq!(fx.results(), vec!["ok", "rojo"]);
}

#[test]
fn the_tests_glob_decides_what_is_handed_to_the_red_run() {
    let fx = Fx::new();
    let head = fx.commit(&[
        ("spec/f_spec.sh", DETECTS),
        ("tests/t_ignored.sh", "true\n"),
        ("src/f.txt", "nuevo\n"),
    ]);
    let mut req = fx.req(&fx.base, &head);
    req.tests_glob = Some("spec/*".into());
    assert_eq!(fx.red(&req).unwrap(), None);
    assert_eq!(fx.runs(), vec!["spec/f_spec.sh"]);
}

#[test]
fn support_files_are_production_and_never_handed_as_tests() {
    let fx = Fx::new();
    fx.commit(&[("tests/conftest.py", "x = 1\n"), ("tests/__init__.py", "")]);
    let base = git(fx.p(), &["rev-parse", "HEAD"]);
    // The fix lives in support: on the base the test sees the old support.
    let head = fx.commit(&[
        ("tests/conftest.py", "x = 2\n"),
        ("tests/__init__.py", "# pkg\n"),
        ("tests/sub/conftest.py", "y = 1\n"),
        ("tests/t_conf.sh", "grep -q 'x = 2' tests/conftest.py\n"),
    ]);
    assert_eq!(fx.red(&fx.req(&base, &head)).unwrap(), None);
    assert_eq!(fx.runs(), vec!["tests/t_conf.sh"]);
    assert_eq!(fx.results(), vec!["rojo"]);
}

#[test]
fn a_new_production_file_is_absent_on_the_base() {
    let fx = Fx::new();
    let head = fx.commit(&[
        ("src/nuevo.sh", "echo hola\n"),
        ("tests/t_nuevo.sh", "test -e src/nuevo.sh\n"),
    ]);
    assert_eq!(fx.red(&fx.req(&fx.base, &head)).unwrap(), None);
    assert_eq!(fx.results(), vec!["rojo"]);
}

#[test]
fn a_behind_head_only_hands_its_own_tests() {
    let fx = Fx::new();
    git(fx.p(), &["checkout", "-q", "-b", "pr"]);
    let head = fx.commit(&[("tests/t_f.sh", DETECTS), ("src/f.txt", "nuevo\n")]);
    git(fx.p(), &["checkout", "-q", "main"]);
    let main = fx.commit(&[("tests/t_main.sh", "true\n"), ("NOTES.md", "x\n")]);
    assert_eq!(fx.red(&fx.req(&main, &head)).unwrap(), None);
    assert_eq!(fx.runs(), vec!["tests/t_f.sh"]);
    // Prose that entered main does not make a PR "prose only".
    git(fx.p(), &["checkout", "-q", "-b", "pr2", &fx.base]);
    let code = fx.commit(&[("src/lib.txt", "def otro\n")]);
    let message = refusal(fx.red(&fx.req(&main, &code)));
    assert!(message.contains("no agrega ni modifica tests"), "{message}");
}

#[test]
fn an_empty_run_is_refused_like_a_vacuous_pass() {
    let fx = Fx::new();
    let head = fx.commit(&[("tests/t_f.sh", "exit 5\n"), ("src/f.txt", "nuevo\n")]);
    let message = refusal(fx.red(&fx.req(&fx.base, &head)));
    assert!(
        message.contains("no corrió ningún test (código 5)"),
        "{message}"
    );
    let head = fx.commit(&[("tests/t_f.sh", "echo 'Ran 0 tests in 0.000s'; exit 1\n")]);
    let message = refusal(fx.red(&fx.req(&fx.base, &head)));
    assert!(message.contains("no corrió ningún test"), "{message}");
    assert_eq!(fx.results(), vec!["vacia", "vacia"]);
}

#[test]
fn a_junit_with_zero_tests_is_empty() {
    let fx = Fx::new();
    let xml = r#"<testsuite tests="0" failures="0" errors="0"></testsuite>"#;
    let head = fx.commit(&[
        (
            "tests/t_f.sh",
            &format!("mkdir -p r && echo '{xml}' > r/j.xml; exit 1\n"),
        ),
        ("src/f.txt", "nuevo\n"),
    ]);
    let mut req = fx.req(&fx.base, &head);
    req.junit = vec!["r/j.xml".into()];
    let message = refusal(fx.red(&req));
    assert!(message.contains("no corrió ningún test"), "{message}");
}

#[test]
fn a_committed_junit_never_stands_for_the_red_run() {
    let fx = Fx::new();
    let green = r#"<testsuite tests="1" failures="0" errors="0"><testcase classname="m" name="a"/></testsuite>"#;
    fx.commit(&[("r/j.xml", green)]);
    let base = git(fx.p(), &["rev-parse", "HEAD"]);
    let head = fx.commit(&[("tests/t_f.sh", DETECTS), ("src/f.txt", "nuevo\n")]);
    let mut req = fx.req(&base, &head);
    req.junit = vec!["r/j.xml".into()];
    assert_eq!(fx.red(&req).unwrap(), None);
    assert_eq!(fx.results(), vec!["rojo"]);
}

#[test]
fn a_load_error_the_pr_does_not_explain_is_refused() {
    for (output, file) in [
        (
            "ImportError: cannot import name 'fantasma' from 'lib'",
            None,
        ),
        ("ModuleNotFoundError: No module named 'x'", None),
        ("SyntaxError: invalid syntax", None),
        // A name the test itself adds does not explain its own load error.
        (
            "ImportError: cannot import name 'solo_test'",
            Some(("tests/t_f.sh", "solo_test")),
        ),
        // A symbol already on the base does not either.
        ("ImportError: cannot import name 'viejo' from 'lib'", None),
    ] {
        let fx = Fx::new();
        let mut test = format!("echo \"{output}\"; exit 1\n");
        if let Some((_, extra)) = file {
            test.push_str(&format!("# {extra}\n"));
        }
        let head = fx.commit(&[
            ("tests/t_f.sh", &test),
            ("src/lib.txt", "def viejo\ndef nuevo\n"),
        ]);
        let message = refusal(fx.red(&fx.req(&fx.base, &head)));
        assert!(
            message.contains("el test no carga sobre la base"),
            "{output}: {message}"
        );
        assert_eq!(fx.results(), vec!["carga"], "{output}");
        assert!(fx.cache().is_empty());
    }
}

#[test]
fn a_load_error_naming_what_the_pr_adds_detects() {
    // A symbol a production file gains, in any language.
    let fx = Fx::new();
    let head = fx.commit(&[
        (
            "tests/t_f.sh",
            "echo \"ImportError: cannot import name 'nuevo' from 'lib'\"; exit 1\n",
        ),
        ("src/lib.txt", "def viejo\ndef nuevo\n"),
    ]);
    assert_eq!(fx.red(&fx.req(&fx.base, &head)).unwrap(), None);
    assert_eq!(fx.results(), vec!["rojo"]);
    // A file the PR adds.
    let fx = Fx::new();
    let head = fx.commit(&[
        (
            "tests/t_f.sh",
            "echo \"Error: Cannot find module './modulo'\"; exit 1\n",
        ),
        ("src/modulo.ts", "export const a = 1\n"),
    ]);
    assert_eq!(fx.red(&fx.req(&fx.base, &head)).unwrap(), None);
    // A failed assertion plus a load error is a failure, not a load error.
    let fx = Fx::new();
    let head = fx.commit(&[
        (
            "tests/t_f.sh",
            "echo 'FAIL: test_x'; echo 'ImportError: x'; exit 1\n",
        ),
        ("src/f.txt", "nuevo\n"),
    ]);
    assert_eq!(fx.red(&fx.req(&fx.base, &head)).unwrap(), None);
}

fn junit_case(errors: &[&str], failures: usize) -> String {
    let mut cases = String::new();
    for i in 0..failures {
        cases.push_str(&format!(
            "<testcase classname=\"m\" name=\"f{i}\"><failure message=\"x\"/></testcase>"
        ));
    }
    for (i, e) in errors.iter().enumerate() {
        cases.push_str(&format!(
            "<testcase classname=\"m\" name=\"e{i}\"><error message=\"{e}\"/></testcase>"
        ));
    }
    format!(
        "<testsuite tests=\"{}\" failures=\"{failures}\" errors=\"{}\">{cases}</testsuite>",
        failures + errors.len(),
        errors.len()
    )
}

fn junit_red(errors: &[&str], failures: usize) -> (Fx, Result<Option<String>, Error>) {
    let fx = Fx::new();
    let xml = junit_case(errors, failures).replace('"', "\\\"");
    let head = fx.commit(&[
        (
            "tests/t_f.sh",
            &format!("mkdir -p r && echo \"{xml}\" > r/j.xml; exit 1\n"),
        ),
        ("src/lib.txt", "def viejo\ndef nuevo\ndef otro\n"),
    ]);
    let mut req = fx.req(&fx.base, &head);
    req.junit = vec!["r/j.xml".into()];
    let answer = fx.red(&req);
    (fx, answer)
}

#[test]
fn junit_failures_without_errors_detect() {
    let (fx, answer) = junit_red(&[], 1);
    assert_eq!(answer.unwrap(), None);
    assert_eq!(fx.results(), vec!["rojo"]);
}

#[test]
fn junit_failures_with_legitimate_errors_detect() {
    let (_, answer) = junit_red(
        &[
            "ImportError: cannot import name 'nuevo'",
            "ImportError: cannot import name 'otro'",
        ],
        1,
    );
    assert_eq!(answer.unwrap(), None);
}

#[test]
fn every_junit_error_must_be_legitimate_not_only_the_last() {
    for errors in [
        [
            "ImportError: cannot import name 'fantasma'",
            "ImportError: cannot import name 'nuevo'",
        ],
        [
            "ImportError: cannot import name 'nuevo'",
            "ImportError: cannot import name 'fantasma'",
        ],
    ] {
        let (fx, answer) = junit_red(&errors, 2);
        let message = refusal(answer);
        assert!(
            message.contains("1 de 2 errores no es legítimo"),
            "{message}"
        );
        assert!(message.contains("fantasma"), "{message}");
        assert_eq!(fx.results(), vec!["carga"]);
    }
}

#[test]
fn an_undeclared_red_command_is_a_config_error_and_a_renounce_skips_it() {
    let fx = Fx::new();
    let head = fx.commit(&[("tests/t_f.sh", DETECTS), ("src/f.txt", "nuevo\n")]);
    let mut req = fx.req(&fx.base, &head);
    req.command = None;
    let message = refusal(fx.red(&req));
    assert!(message.contains("no declara `rojo"), "{message}");
    req.command = Some("sh run.sh".into());
    assert!(refusal(fx.red(&req)).contains("no declara `rojo"));
    req.renounced = true;
    assert_eq!(fx.red(&req).unwrap(), None);
    assert!(fx.runs().is_empty() && fx.rows().is_empty());
}

#[test]
fn test_paths_are_shell_quoted() {
    let fx = Fx::new();
    let head = fx.commit(&[("tests/t f.sh", DETECTS), ("src/f.txt", "nuevo\n")]);
    assert_eq!(fx.red(&fx.req(&fx.base, &head)).unwrap(), None);
    assert_eq!(fx.runs(), vec!["tests/t f.sh"]);
}

#[test]
fn the_timeout_refuses_and_is_not_cached() {
    let fx = Fx::new();
    let head = fx.commit(&[("tests/t_f.sh", "sleep 5\n"), ("src/f.txt", "nuevo\n")]);
    let mut req = fx.req(&fx.base, &head);
    req.timeout_s = 1.0;
    let message = refusal(fx.red(&req));
    assert!(message.contains("excedió el tope"), "{message}");
    assert_eq!(fx.results(), vec!["tope"]);
    assert!(fx.cache().is_empty());
}

#[test]
fn an_orphan_lock_of_a_dead_process_is_reclaimed() {
    let fx = Fx::new();
    let head = fx.commit(&[("tests/t_f.sh", DETECTS), ("src/f.txt", "nuevo\n")]);
    let lock: PathBuf = fx
        .gestion
        .path()
        .join(".sesiones")
        .join(format!("rojo-{}.lock", &head[..12]));
    std::fs::create_dir_all(&lock).unwrap();
    std::fs::write(lock.join("pid"), "999999").unwrap();
    assert_eq!(fx.red(&fx.req(&fx.base, &head)).unwrap(), None);
    assert!(!lock.exists(), "the lock is released after the run");
}
