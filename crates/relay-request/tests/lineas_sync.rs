//! `linea sincronizar` against real repos.
//!
//! Replaces the git/subprocess doubles of
//! `scripts/tests/unit/worktree/test_encolar_al_dia.py`, which the Rust sync
//! no longer goes through.
#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

use relay_request::lineas_sync::{en_linea, sincronizar_linea};
use serde_json::{json, Value};

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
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

struct Linea {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    otro: PathBuf,
    dir: PathBuf,
}

/// Project cloned from a bare origin, line `x` on `pm/x` with the cycle's
/// marker, and a second clone that pushes to main.
fn linea() -> Linea {
    let tmp = tempfile::tempdir().unwrap();
    let base = relay_core::fs::canonical(tmp.path()).unwrap();
    let (bare, repo, otro, root) = (
        base.join("o.git"),
        base.join("app"),
        base.join("otro"),
        base.join("inbox"),
    );
    std::fs::create_dir_all(root.join(".lineas")).unwrap();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    git(
        &base,
        &["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()],
    );
    git(
        &base,
        &[
            "clone",
            "-q",
            &relay_core::fs::url_git_local(&bare),
            repo.to_str().unwrap(),
        ],
    );
    std::fs::write(repo.join("a.txt"), "base\n").unwrap();
    git(&repo, &["add", "a.txt"]);
    git(&repo, &["commit", "-q", "-m", "base"]);
    git(&repo, &["push", "-q", "origin", "HEAD:main"]);
    git(
        &base,
        &[
            "clone",
            "-q",
            &relay_core::fs::url_git_local(&bare),
            otro.to_str().unwrap(),
        ],
    );
    let dir = base.join("linea-x");
    git(
        &repo,
        &["worktree", "add", "-q", "-b", "pm/x", dir.to_str().unwrap()],
    );
    let gitdir = git(&dir, &["rev-parse", "--absolute-git-dir"]);
    let marker = json!({"branch": "pm/x", "directory": dir});
    std::fs::write(
        Path::new(&gitdir).join("scrum-dev.json"),
        marker.to_string(),
    )
    .unwrap();
    let ln = json!({"linea": "x", "project": repo, "branch": "pm/x", "directory": dir});
    std::fs::write(root.join(".lineas/x.json"), ln.to_string()).unwrap();
    Linea {
        _tmp: tmp,
        root,
        otro,
        dir,
    }
}

impl Linea {
    fn commit_main(&self, contenido: &str) -> String {
        std::fs::write(self.otro.join("a.txt"), contenido).unwrap();
        git(&self.otro, &["commit", "-q", "-am", "main avanza"]);
        git(&self.otro, &["push", "-q", "origin", "HEAD:main"]);
        git(&self.otro, &["rev-parse", "HEAD"])
    }
    fn commit_linea(&self, contenido: &str) -> String {
        std::fs::write(self.dir.join("a.txt"), contenido).unwrap();
        git(&self.dir, &["commit", "-q", "-am", "línea avanza"]);
        git(&self.dir, &["rev-parse", "HEAD"])
    }
    fn registro(&self) -> Value {
        serde_json::from_str(&std::fs::read_to_string(self.root.join(".lineas/x.json")).unwrap())
            .unwrap()
    }
    fn merge_en_curso(&self) -> bool {
        Command::new("git")
            .arg("-C")
            .arg(&self.dir)
            .args(["rev-parse", "-q", "--verify", "MERGE_HEAD"])
            .status()
            .unwrap()
            .success()
    }
}

/// A line behind main without conflicts gets main merged in.
#[test]
fn a_line_behind_main_merges_it() {
    let l = linea();
    l.commit_linea("línea\n");
    std::fs::write(l.otro.join("b.txt"), "b\n").unwrap();
    git(&l.otro, &["add", "b.txt"]);
    git(&l.otro, &["commit", "-q", "-m", "b"]);
    git(&l.otro, &["push", "-q", "origin", "HEAD:main"]);
    let main = git(&l.otro, &["rev-parse", "HEAD"]);
    let r = sincronizar_linea(&l.root, "x", true).unwrap();
    assert_eq!(r["main"], json!(main));
    assert_eq!(r["head"], json!(git(&l.dir, &["rev-parse", "HEAD"])));
    git(&l.dir, &["merge-base", "--is-ancestor", &main, "HEAD"]);
}

/// Was `test_conflicto_aborta_deja_sha_intacto_y_nombra_archivos`.
#[test]
fn a_conflict_with_abort_leaves_the_line_intact_and_names_the_files() {
    let l = linea();
    let tip = l.commit_linea("línea\n");
    l.commit_main("main\n");
    let e = sincronizar_linea(&l.root, "x", true).unwrap_err();
    assert!(e.contains("línea intacta") && e.ends_with("a.txt"), "{e}");
    assert_eq!(git(&l.dir, &["rev-parse", "HEAD"]), tip);
    assert!(!l.merge_en_curso());
}

/// Was `test_linea_sincronizar_manual_no_aborta_conflicto`.
#[test]
fn a_manual_sync_leaves_the_conflict_for_the_pm() {
    let l = linea();
    l.commit_linea("línea\n");
    l.commit_main("main\n");
    let e = sincronizar_linea(&l.root, "x", false).unwrap_err();
    assert!(e.ends_with("repite linea sincronizar"), "{e}");
    assert!(l.merge_en_curso());
}

/// Was `test_merge_preexistente_se_propaga_sin_abortar` and
/// `test_merge_ajeno_entre_lectura_y_candado_no_se_aborta`: a merge already in
/// progress when the lock is held is refused and never aborted.
#[test]
fn a_merge_already_in_progress_is_refused_not_aborted() {
    let l = linea();
    l.commit_linea("línea\n");
    l.commit_main("main\n");
    git(&l.dir, &["fetch", "-q", "origin"]);
    let ajeno = Command::new("git")
        .arg("-C")
        .arg(&l.dir)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "merge",
            "origin/main",
        ])
        .output()
        .unwrap();
    assert!(!ajeno.status.success());
    let e = sincronizar_linea(&l.root, "x", true).unwrap_err();
    assert!(e.starts_with("merge en curso en"), "{e}");
    assert!(l.merge_en_curso());
}

/// `_on_line`: a dirty worktree, another branch or a foreign marker is refused.
#[test]
fn the_line_check_refuses_dirty_foreign_or_off_branch_worktrees() {
    let l = linea();
    let ln = l.registro();
    assert_eq!(en_linea(&ln).unwrap(), git(&l.dir, &["rev-parse", "HEAD"]));
    std::fs::write(l.dir.join("suelto.txt"), "x").unwrap();
    assert_eq!(
        en_linea(&ln).unwrap_err(),
        "el worktree tiene cambios sin commit o archivos sin seguimiento: suelto.txt"
    );
    std::fs::remove_file(l.dir.join("suelto.txt")).unwrap();
    let mut otra = ln.clone();
    otra["branch"] = json!("pm/otra");
    assert_eq!(
        en_linea(&otra).unwrap_err(),
        "metadata de la línea no coincide"
    );
    git(&l.dir, &["checkout", "-q", "-b", "desvio"]);
    assert_eq!(
        en_linea(&ln).unwrap_err(),
        "el worktree de la línea no está en pm/x"
    );
}
