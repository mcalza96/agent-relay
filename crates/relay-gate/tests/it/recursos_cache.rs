//! RESOURCES-CACHE in the gate: `deliver` and `full` run their phases with the
//! declared `[resources.cache]` env (`{dir}` expanded, `dir` created); without
//! the section nothing is added, and a missing `requires` stays green with one
//! warning instead of red.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_gate::delivery::{deliver, full, FullRequest, Outcome, Request};
use relay_git::arbol::GitCli;
use serde_json::Value;
use std::path::Path;
use std::process::Command;

const PASS: &str = r#"<testsuite tests="2" failures="0" errors="0"><testcase classname="m" name="a"/><testcase classname="m" name="b"/></testsuite>"#;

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

/// Temp repo with `config` as `.agent-relay/proyecto.toml` and a passing JUnit fixture.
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
    git(p, &["add", "."]);
    git(p, &["commit", "-q", "-m", "base"]);
    let head = git(p, &["rev-parse", "HEAD"]);
    (project, gestion, head)
}

fn deliver_report(project: &Path, gestion: &Path, head: &str) -> relay_gate::delivery::Report {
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

/// A program every platform has on PATH, for `requires` to find.
fn programa_del_sistema() -> &'static str {
    if cfg!(windows) {
        "cmd"
    } else {
        "sh"
    }
}

fn cache_config(dir: &Path, requires: &str) -> String {
    format!(
        "gate_entrega = [\"mkdir -p r && cp fx/pass.xml r/a.xml && \
         echo cache wrapper=$RUSTC_WRAPPER dir=$SCCACHE_DIR\"]\n\
         junit = [\"r/a.xml\"]\n\
         [resources.cache]\n\
         dir = '{}'\n\
         requires = \"{}\"\n\
         env = {{ RUSTC_WRAPPER = \"sccache\", SCCACHE_DIR = \"{{dir}}\" }}\n",
        dir.display(),
        requires
    )
}

#[test]
fn delivery_runs_phases_with_the_declared_cache_env_and_creates_dir() {
    let cache = tempfile::tempdir().unwrap();
    let dir = cache.path().join("build-cache");
    let (p, g, head) = repo(&cache_config(&dir, programa_del_sistema()));
    let report = deliver_report(p.path(), g.path(), &head);
    assert_eq!(report.outcome, Outcome::Ok);
    let esperado = dir.display().to_string();
    assert!(
        report.output.contains("cache wrapper=sccache"),
        "phases see the declared env: {}",
        report.output
    );
    assert!(
        report.output.contains(&format!("dir={esperado}")),
        "{}",
        report.output
    );
    assert!(dir.is_dir(), "the gate run creates dir");
}

#[test]
fn delivery_without_resources_adds_no_env() {
    let (p, g, head) = repo(
        "gate_entrega = [\"mkdir -p r && cp fx/pass.xml r/a.xml && echo cache wrapper=$RUSTC_WRAPPER\"]\n\
         junit = [\"r/a.xml\"]\n",
    );
    let report = deliver_report(p.path(), g.path(), &head);
    assert_eq!(report.outcome, Outcome::Ok);
    assert!(
        report.output.contains("cache wrapper="),
        "{}",
        report.output
    );
    assert!(
        !report.output.contains("wrapper=sccache"),
        "{}",
        report.output
    );
}

#[test]
fn delivery_with_missing_requires_stays_green_warns_once_and_builds() {
    let cache = tempfile::tempdir().unwrap();
    let dir = cache.path().join("build-cache");
    let (p, g, head) = repo(&cache_config(&dir, "relay-cache-falta-xyz"));
    let report = deliver_report(p.path(), g.path(), &head);
    assert_eq!(
        report.outcome,
        Outcome::Ok,
        "fail-open: the build still works"
    );
    assert!(
        !report.output.contains("wrapper=sccache"),
        "no env is injected: {}",
        report.output
    );
    let rows = book(g.path());
    assert_eq!(rows.len(), 1);
    let avisos = rows[0]["avisos"].as_array().cloned().unwrap_or_default();
    let mios: Vec<&Value> = avisos
        .iter()
        .filter(|a| {
            a.as_str()
                .is_some_and(|s| s.contains("relay-cache-falta-xyz"))
        })
        .collect();
    assert_eq!(mios.len(), 1, "exactly one warning: {avisos:?}");
    assert!(!dir.exists(), "fail-open: without env nothing is created");
}

#[test]
fn full_runs_phases_with_the_declared_cache_env() {
    let cache = tempfile::tempdir().unwrap();
    let dir = cache.path().join("build-cache");
    let root = tempfile::tempdir().unwrap();
    let gestion = tempfile::tempdir().unwrap();
    let p = root.path().join("app");
    std::fs::create_dir_all(p.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(p.join("fx")).unwrap();
    git(&p, &["init", "-q", "-b", "main"]);
    git(&p, &["config", "user.email", "t@t"]);
    git(&p, &["config", "user.name", "t"]);
    let config = format!(
        "gate = [\"mkdir -p r && cp fx/pass.xml r/a.xml && \
         echo cache wrapper=$RUSTC_WRAPPER dir=$SCCACHE_DIR\"]\n\
         junit = [\"r/a.xml\"]\n\
         [resources.cache]\n\
         dir = '{}'\n\
         requires = \"{}\"\n\
         env = {{ RUSTC_WRAPPER = \"sccache\", SCCACHE_DIR = \"{{dir}}\" }}\n",
        dir.display(),
        programa_del_sistema()
    );
    std::fs::write(p.join(".agent-relay/proyecto.toml"), config).unwrap();
    relay_gate::arbol_generado::escribir_vigente(&p).unwrap();
    std::fs::write(p.join("fx/pass.xml"), PASS).unwrap();
    git(&p, &["add", "."]);
    git(&p, &["commit", "-q", "-m", "base"]);
    let head = git(&p, &["rev-parse", "HEAD"]);
    let req = FullRequest {
        project: p.clone(),
        gestion: gestion.path().to_path_buf(),
        head: head.clone(),
        stage: Some("mergear".to_string()),
        class: "mejora".to_string(),
        ..FullRequest::default()
    };
    let report = full(&req, &GitCli, root.path()).unwrap();
    assert_eq!(report.outcome, Outcome::Ok);
    let esperado = dir.display().to_string();
    assert!(
        report.output.contains("cache wrapper=sccache"),
        "{}",
        report.output
    );
    assert!(
        report.output.contains(&format!("dir={esperado}")),
        "{}",
        report.output
    );
    assert!(dir.is_dir(), "the gate run creates dir");
}
