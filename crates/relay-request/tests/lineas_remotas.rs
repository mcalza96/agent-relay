//! `linea podar-remotas` against a real repo and a bare origin.
#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

use relay_request::lineas_remotas::{podar_remotas, FUERA_DE_MAIN};
use serde_json::{json, Value};

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    assert!(ok, "git {args:?}");
}

struct Fixture {
    _tmp: tempfile::TempDir,
    repo: PathBuf,
    bare: PathBuf,
    root: PathBuf,
}

fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let (repo, bare, root) = (
        tmp.path().join("repo"),
        tmp.path().join("origin.git"),
        tmp.path().join("inbox"),
    );
    std::fs::create_dir_all(root.join(".lineas")).unwrap();
    std::fs::create_dir_all(&repo).unwrap();
    git(
        tmp.path(),
        &["init", "-q", "--bare", bare.to_str().unwrap()],
    );
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["config", "user.name", "Test"]);
    git(&repo, &["config", "user.email", "test@example.invalid"]);
    std::fs::write(repo.join("f"), "base\n").unwrap();
    git(&repo, &["add", "f"]);
    git(&repo, &["commit", "-qm", "base"]);
    git(
        &repo,
        &[
            "remote",
            "add",
            "origin",
            &relay_core::fs::url_git_local(&bare),
        ],
    );
    git(&repo, &["push", "-q", "origin", "main"]);
    git(&repo, &["fetch", "-q", "origin"]);
    Fixture {
        _tmp: tmp,
        repo,
        bare,
        root,
    }
}

impl Fixture {
    fn line(&self, name: &str) {
        let data = json!({"linea": name, "project": self.repo, "branch": format!("pm/{name}")});
        std::fs::write(
            self.root.join(".lineas").join(format!("{name}.json")),
            data.to_string(),
        )
        .unwrap();
    }

    fn remote_branch(&self, name: &str, outside: bool) {
        let rama = format!("pm/{name}");
        git(&self.repo, &["branch", &rama, "main"]);
        if outside {
            git(&self.repo, &["checkout", "-q", &rama]);
            std::fs::write(self.repo.join("f"), "outside\n").unwrap();
            git(&self.repo, &["commit", "-qam", "outside"]);
            git(&self.repo, &["checkout", "-q", "main"]);
        }
        git(&self.repo, &["push", "-q", "origin", &rama]);
        git(&self.repo, &["fetch", "-q", "origin"]);
    }

    fn exists_remote(&self, name: &str) -> bool {
        Command::new("git")
            .arg("--git-dir")
            .arg(&self.bare)
            .args([
                "show-ref",
                "--verify",
                "--quiet",
                &format!("refs/heads/pm/{name}"),
            ])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
}

#[test]
fn prunes_only_integrated_branches_and_is_idempotent() {
    let f = fixture();
    f.remote_branch("closed", false);
    f.remote_branch("open", true);
    f.remote_branch("discarded", true);
    for name in ["closed", "open", "discarded"] {
        f.line(name);
    }
    let esperado = json!({"borradas": ["closed"], "conservadas": ["discarded", "open"]});
    assert_eq!(podar_remotas(&f.root, None).unwrap(), esperado);
    assert!(!f.exists_remote("closed"));
    assert!(f.exists_remote("open"));
    assert!(f.exists_remote("discarded"));
    assert_eq!(podar_remotas(&f.root, None).unwrap(), esperado);
}

#[test]
fn one_line_never_touches_the_other_lines() {
    let f = fixture();
    f.remote_branch("propia", false);
    f.remote_branch("ajena", false);
    f.line("propia");
    f.line("ajena");
    assert_eq!(
        podar_remotas(&f.root, Some("propia")).unwrap(),
        json!({"borradas": ["propia"], "conservadas": []})
    );
    assert!(f.exists_remote("ajena"));
}

#[test]
fn a_tip_outside_main_is_kept_and_noted_in_the_record() {
    let f = fixture();
    f.remote_branch("outside", true);
    f.line("outside");
    let r = podar_remotas(&f.root, None).unwrap();
    assert_eq!(r["conservadas"], json!(["outside"]));
    assert!(f.exists_remote("outside"));
    let guardado = relay_request::lineas::leer(&f.root, "outside").unwrap();
    assert_eq!(guardado["rama-remota"], json!(FUERA_DE_MAIN));
}

mod retiro {
    use super::*;
    use relay_request::lineas_retiro::retirar_linea;

    fn worktree(f: &Fixture, name: &str) -> (PathBuf, Value) {
        let dir = f.repo.parent().unwrap().join(format!("wt-{name}"));
        git(
            &f.repo,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                &format!("pm/{name}"),
                dir.to_str().unwrap(),
            ],
        );
        let ln = json!({"linea": name, "project": f.repo, "branch": format!("pm/{name}"), "directory": dir});
        (dir, ln)
    }

    fn rama_local(f: &Fixture, name: &str) -> bool {
        Command::new("git")
            .arg("-C")
            .arg(&f.repo)
            .args([
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("refs/heads/pm/{name}"),
            ])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }

    #[test]
    fn retire_removes_an_unlocked_worktree_and_its_branch_and_records_the_tip() {
        let f = fixture();
        let (dir, ln) = worktree(&f, "x");
        let r = retirar_linea(&f.root, &ln, &json!({"estado": "cerrada"}), false, None).unwrap();
        assert!(!dir.exists());
        assert!(!rama_local(&f, "x"));
        assert_eq!(r["estado"], json!("cerrada"));
        assert_eq!(r["sha_final"].as_str().map(str::len), Some(40));
        // FUENTE-UNICA-S8: the record lives in eventos.db.
        let guardado = relay_request::lineas::leer(&f.root, "x").unwrap();
        assert_eq!(guardado, r);
        let again = retirar_linea(&f.root, &r, &json!({}), false, None).unwrap();
        assert_eq!(again["sha_final"], r["sha_final"]);
    }

    #[test]
    fn a_branch_that_moved_since_the_read_stops_the_retire() {
        let f = fixture();
        let (_dir, ln) = worktree(&f, "y");
        let otro = "0".repeat(40);
        let e = retirar_linea(&f.root, &ln, &json!({}), true, Some(&otro)).unwrap_err();
        assert_eq!(e, "la rama avanzó durante el retiro");
        assert!(rama_local(&f, "y"));
    }

    #[test]
    fn a_gone_branch_records_the_head_it_was_given() {
        let f = fixture();
        let ln = json!({"linea": "z", "project": f.repo, "branch": "pm/z", "directory": "/nonexistent/z"});
        let head = "a".repeat(40);
        let r = retirar_linea(&f.root, &ln, &json!({"motivo": "m"}), true, Some(&head)).unwrap();
        assert_eq!(r["sha_final"], json!(head));
        assert!(r.get("sha_remoto").is_none());
    }
}
