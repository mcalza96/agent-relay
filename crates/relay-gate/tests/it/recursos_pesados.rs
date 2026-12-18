//! RESOURCES-SLOTS in the gate: phases run with the heavy-shim PATH, so
//! gate workers take their slots from the same machine limit as the devs.
//! Without `[resources.heavy]` the PATH is untouched (criterion 4).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_gate::delivery::{deliver, Outcome, Request};
use relay_git::arbol::GitCli;
use std::path::Path;
use std::process::Command;

const PASS: &str = r#"<testsuite tests="2" failures="0" errors="0"><testcase classname="m" name="a"/><testcase classname="m" name="b"/></testsuite>"#;

fn git(dir: &Path, args: &[&str]) {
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
}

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
    let out = Command::new("git")
        .arg("-C")
        .arg(p)
        .args(["rev-parse", "HEAD"])
        .output()
        .unwrap();
    let head = String::from_utf8_lossy(&out.stdout).trim().to_string();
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

// The gate takes heavy slots through the same shim PATH as the devs: with
// `[resources.heavy]` the phases see the shims first on PATH.
#[test]
fn gate_phases_run_with_the_heavy_shim_path() {
    let (p, g, head) = repo(
        "gate_entrega = [\"mkdir -p r && cp fx/pass.xml r/a.xml && echo PATH=$PATH\"]\n\
         junit = [\"r/a.xml\"]\n\
         [resources.heavy]\n\
         commands = [\"cargo build\"]\n",
    );
    let report = deliver_report(p.path(), g.path(), &head);
    assert_eq!(report.outcome, Outcome::Ok);
    // The shims live under the machine dir, which the test setup points at
    // a scratch dir: never the real `~/.agent-relay`.
    let maquina = relay_core::entorno::agent_relay_dir().expect("machine dir");
    let shims = maquina.join("shims").to_string_lossy().into_owned();
    assert!(
        report.output.contains(&shims),
        "phases must inherit the slot PATH under {shims}: {}",
        report.output
    );
}

// Without `[resources.heavy]` the gate PATH is untouched: the phase sees
// exactly the ambient PATH. It may already carry shims from an outer
// session; the gate must add none of its own.
#[test]
fn gate_phases_without_heavy_have_no_shim_path() {
    let (p, g, head) = repo(
        "gate_entrega = [\"mkdir -p r && cp fx/pass.xml r/a.xml && echo PATH=$PATH\"]\n\
         junit = [\"r/a.xml\"]\n",
    );
    let before = std::env::var_os("PATH").unwrap_or_default();
    let report = deliver_report(p.path(), g.path(), &head);
    assert_eq!(report.outcome, Outcome::Ok);
    let seen = format!("PATH={}", before.to_string_lossy());
    assert!(
        report.output.contains(&seen),
        "no heavy section means the PATH is untouched: {}",
        report.output
    );
}
