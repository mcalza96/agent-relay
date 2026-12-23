//! The machine's `local.toml` in the gate: it reaches the environment of the
//! phases from the main checkout, never the phases, and never another project.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::testkit::git::run as git;
use relay_core::testkit::home::IsolatedHome;
use relay_gate::delivery::{
    claves_gate_cambiadas, config_del_arbol, deliver, full, maquina, FullRequest, Outcome, Request,
};
use relay_gate::tree::con_entorno_dev;
use relay_git::arbol::GitCli;
use std::collections::BTreeMap;
use std::path::Path;

const PASS: &str = r#"<testsuite tests="1" failures="0" errors="0"><testcase classname="m" name="a"/></testsuite>"#;

/// A repo whose phase prints the resource variables it runs with.
fn repo(root: &Path) -> String {
    let phase = "mkdir -p r && cp fx/pass.xml r/a.xml && \
                 echo seen store=$STORE jobs=$CARGO_BUILD_JOBS threads=$NEXTEST_TEST_THREADS.";
    let requires = if cfg!(windows) { "cmd" } else { "sh" };
    let config = format!(
        "gate = [\"{phase}\"]\ngate_entrega = [\"{phase}\"]\njunit = [\"r/a.xml\"]\n\
         [entorno_dev]\nCARGO_BUILD_JOBS = \"4\"\n\
         [estado]\ncaches = [\"target\"]\npiloto = false\n\
         [resources.cache]\nrequires = \"{requires}\"\nenv = {{ STORE = \"{{dir}}\" }}\n"
    );
    std::fs::create_dir_all(root.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(root.join("fx")).unwrap();
    relay_core::testkit::repo::git::init(root, ".agent-relay/proyecto.toml", &config).unwrap();
    std::fs::write(root.join(".gitignore"), ".agent-relay/local.toml\n").unwrap();
    relay_gate::arbol_generado::escribir_vigente(root).unwrap();
    std::fs::write(root.join("fx/pass.xml"), PASS).unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "base"]);
    git(root, &["rev-parse", "HEAD"])
}

fn set_local(root: &Path, store: &Path) {
    let text = format!(
        "gate = [\"echo loosened\"]\ngate_entrega = [\"echo loosened\"]\n\
         [estado]\npiloto = true\n\
         [resources.cache]\ndir = '{}'\n\
         [gate_entorno]\nCARGO_BUILD_JOBS = \"9\"\nNEXTEST_TEST_THREADS = \"7\"\n",
        store.display()
    );
    std::fs::write(root.join(".agent-relay/local.toml"), text).unwrap();
}

/// Output of the delivery gate and of the merge gate over `project`.
fn gates(project: &Path, head: &str) -> [String; 2] {
    let gestion = tempfile::tempdir().unwrap();
    let delivery = Request {
        project: project.to_path_buf(),
        gestion: gestion.path().to_path_buf(),
        head: head.to_string(),
        class: "mejora".to_string(),
        ..Request::default()
    };
    let merge = FullRequest {
        project: project.to_path_buf(),
        gestion: gestion.path().to_path_buf(),
        head: head.to_string(),
        stage: Some("mergear".to_string()),
        // The checkout's green of this tree must not stand in for the run.
        regate: Some("test".to_string()),
        class: "mejora".to_string(),
        ..FullRequest::default()
    };
    let reports = [
        deliver(&delivery, &GitCli, project).unwrap(),
        full(&merge, &GitCli, project).unwrap(),
    ];
    reports.map(|r| {
        assert_eq!(r.outcome, Outcome::Ok, "{}", r.output);
        r.output
    })
}

#[test]
fn both_gates_see_the_main_checkouts_settings_even_from_a_worktree() {
    let base = tempfile::tempdir().unwrap();
    let app = base.path().join("app");
    let head = repo(&app);
    let store = base.path().join("store");
    set_local(&app, &store);
    let linked = base.path().join("linked");
    git(
        &app,
        &["worktree", "add", "-q", "-b", "w", linked.to_str().unwrap()],
    );
    let expected = format!("seen store={} jobs=9 threads=7.", store.display());
    for project in [&app, &linked] {
        for output in gates(project, &head) {
            assert!(
                output.contains(&expected),
                "{}: {expected}: {output}",
                project.display()
            );
            assert!(!output.contains("loosened"), "{output}");
        }
        let (commit, _) = config_del_arbol(&GitCli, project, &head).unwrap();
        assert_eq!(
            maquina(project, &commit).unwrap().state.caches,
            vec!["target".to_string()],
            "the pilot is on in this machine"
        );
    }
}

#[test]
fn another_project_keeps_its_own_environment() {
    let base = tempfile::tempdir().unwrap();
    let (one, other) = (base.path().join("one"), base.path().join("other"));
    repo(&one);
    set_local(&one, &base.path().join("store"));
    let head = repo(&other);
    for output in gates(&other, &head) {
        assert!(
            output.contains("seen store= jobs=4 threads=."),
            "only what the project declares: {output}"
        );
    }
}

#[test]
fn the_gate_keys_are_compared_from_the_commits_alone() {
    let base = tempfile::tempdir().unwrap();
    let app = base.path().join("app");
    let head = repo(&app);
    let (before, _) = config_del_arbol(&GitCli, &app, &head).unwrap();
    set_local(&app, &base.path().join("store"));
    let (after, _) = config_del_arbol(&GitCli, &app, &head).unwrap();
    assert_eq!(before, after, "local.toml never reaches the judged config");
    assert!(claves_gate_cambiadas(&before, &after).is_empty());
}

#[test]
fn without_any_value_the_build_jobs_come_from_the_machine() {
    let _home = IsolatedHome::with_one_slot().with_registry_dir();
    let jobs = |config: &str| {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join(".agent-relay")).unwrap();
        std::fs::write(tmp.path().join(".agent-relay/proyecto.toml"), config).unwrap();
        con_entorno_dev(tmp.path(), &BTreeMap::new()).remove("CARGO_BUILD_JOBS")
    };
    let cores = relay_core::dev_limits::machine_cores();
    let share = relay_core::dev_limits::threads_for(cores, 1).to_string();
    assert_eq!(jobs("gate = \"x\"\n"), Some(share));
    let declared = "[entorno_dev]\nCARGO_BUILD_JOBS = \"3\"\n";
    assert_eq!(jobs(declared).as_deref(), Some("3"));
}
