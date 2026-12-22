//! `entregar` heals the mechanical before the gate with `[retoque] comandos`.
//!
//! The delivery reuses `relay_engine_base::retoque` (the same code `retocar`
//! uses): with the section it runs the commands in the dev worktree before
//! the gate, refuses a failing command, and refuses touched files with the
//! exact commit command. Without the section delivery behaves as before.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::testkit::repo::git::run as git;
use relay_engine::delivery::validate;
use relay_git::arbol::GitCli;
use serde_json::json;
use std::path::{Path, PathBuf};

const ID: &str = "RT-1--PM-x--1";

struct Fixture {
    _tmp: tempfile::TempDir,
    entry: serde_json::Value,
    dir: PathBuf,
    project: PathBuf,
}

/// A gestion with one launched request and its managed worktree.
fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let root = relay_core::fs::canonical(tmp.path()).unwrap();
    std::env::set_var("AGENT_RELAY_DIR", root.join(".agent-relay"));
    let app = root.join("app");
    let base = relay_core::testkit::repo::git::init(&app, "a.txt", "a\n").unwrap();
    let dir = relay_core::fs::worktrees_root(&app).join(ID);
    git(
        &app,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            &format!("dev/{ID}"),
            dir.to_str().unwrap(),
            &base,
        ],
    );
    let gestion = root.join("gestion");
    std::fs::create_dir_all(&gestion).unwrap();
    std::fs::create_dir_all(app.join(".agent-relay")).unwrap();
    let datos = json!({"id": ID, "project": app, "branch": format!("dev/{ID}"), "base": base,
                       "gestion": gestion, "directory": dir});
    std::fs::write(
        app.join(".git")
            .join("worktrees")
            .join(ID)
            .join("relay-dev.json"),
        datos.to_string(),
    )
    .unwrap();
    let mut entry = datos.clone();
    entry["ticket"] = json!("RT-1");
    entry["pm"] = json!("PM-x");
    Fixture {
        _tmp: tmp,
        entry,
        dir,
        project: app,
    }
}

fn commit_all(dir: &Path, message: &str) -> String {
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", message]);
    git(dir, &["rev-parse", "HEAD"])
}

/// A delivery whose head needs a mechanical fix is healed on disk before the
/// gate: the first delivery refuses with the exact commit command, and after
/// the dev commits the healed files the next delivery passes the check.
#[test]
fn mechanical_fix_heals_before_the_gate() {
    let f = fixture();
    std::fs::write(
        f.project.join(".agent-relay/proyecto.toml"),
        "[retoque]\ncomandos = [\"printf 'healed\\n' > a.txt\"]\n",
    )
    .unwrap();
    std::fs::write(f.dir.join("a.txt"), "unhealed\n").unwrap();
    let sha = commit_all(&f.dir, "work without mechanical fix");
    // The head still carries the unhealed bytes; healing fixes the worktree.
    let err = validate(&GitCli, f.entry.clone(), &sha, &f.dir, None).unwrap_err();
    assert!(err.contains("cambios mec"), "{err}");
    assert!(
        err.contains(&format!("git -C {} add -u", f.dir.display())),
        "{err}"
    );
    assert_eq!(
        std::fs::read_to_string(f.dir.join("a.txt")).unwrap(),
        "healed\n",
        "the retoque command healed the worktree before the gate"
    );
    // The dev commits the mechanical fix and delivers the healed head.
    let healed = commit_all(&f.dir, "mechanical fix");
    let (_, got, _, _) = validate(&GitCli, f.entry.clone(), &healed, &f.dir, None)
        .expect("the healed head passes the delivery checks");
    assert_eq!(got, healed);
}

/// Delivering with uncommitted mechanical changes fails with the exact command.
#[test]
fn uncommitted_mechanical_changes_fail_with_the_exact_command() {
    let f = fixture();
    std::fs::write(
        f.project.join(".agent-relay/proyecto.toml"),
        "[retoque]\ncomandos = [\"true\"]\n",
    )
    .unwrap();
    std::fs::write(f.dir.join("b.txt"), "b\n").unwrap();
    let sha = commit_all(&f.dir, "work");
    std::fs::write(f.dir.join("b.txt"), "uncommitted mechanical edit\n").unwrap();
    let exact = format!(
        "git -C {} add -u && git -C {} commit",
        f.dir.display(),
        f.dir.display()
    );
    let err = validate(&GitCli, f.entry.clone(), &sha, &f.dir, None).unwrap_err();
    assert!(err.contains(&exact), "exact commit command: {err}");
}

/// Without `[retoque]` delivery behaves as before: no healing, no refusal.
#[test]
fn without_retoque_delivery_behaves_as_before() {
    let f = fixture();
    std::fs::write(f.project.join(".agent-relay/proyecto.toml"), "ui = false\n").unwrap();
    std::fs::write(f.dir.join("b.txt"), "b\n").unwrap();
    let sha = commit_all(&f.dir, "work");
    // Clean tree passes the request checks.
    validate(&GitCli, f.entry.clone(), &sha, &f.dir, None)
        .expect("clean delivery without retoque passes");
    // A dirty tree stays a listed error, not a refusal with a commit command.
    std::fs::write(f.dir.join("suelto.txt"), "x\n").unwrap();
    let (_, _, errors, _) = validate(&GitCli, f.entry.clone(), &sha, &f.dir, None)
        .expect("dirty delivery without retoque lists the dirt");
    assert!(
        errors.iter().any(|e| e.contains("suelto.txt")),
        "{errors:?}"
    );
    assert!(errors.iter().all(|e| !e.contains("git -C")), "{errors:?}");
}
