//! `cerrar --integrado`: a squash merge of the delivered commits counts as
//! integrated, while a squash missing a hunk is still refused (temp repos).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_engine::cierre_git::integrado;
use relay_git::arbol::GitCli;
use std::path::Path;
use std::process::Command;

fn git(repo: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn commit(repo: &Path, archivo: &str, texto: &str) -> String {
    let ruta = repo.join(archivo);
    std::fs::create_dir_all(ruta.parent().unwrap()).unwrap();
    std::fs::write(ruta, texto).unwrap();
    git(repo, &["add", "."]);
    git(repo, &["commit", "-qm", archivo]);
    git(repo, &["rev-parse", "HEAD"])
}

fn repo() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    git(d.path(), &["init", "-q", "-b", "main"]);
    git(d.path(), &["config", "user.email", "t@t"]);
    git(d.path(), &["config", "user.name", "t"]);
    d
}

/// Two delivered commits, then main moves (unrelated file) and the squash
/// lands on top: the single commit carries the whole change.
fn montaje() -> (tempfile::TempDir, String, String, std::path::PathBuf) {
    let d = repo();
    let p = d.path();
    let base = commit(p, "base.txt", "base\n");
    git(p, &["checkout", "-qb", "dev", &base]);
    commit(p, "a.txt", "uno\n");
    let tip = commit(p, "b.txt", "dos\n");
    git(p, &["checkout", "-q", "main"]);
    commit(p, "otra.txt", "main sigue\n");
    let dir = p.to_path_buf();
    (d, base, tip, dir)
}

#[test]
fn a_squash_of_two_delivered_commits_is_integrated() {
    let (_d, base, tip, dir) = montaje();
    let p = dir.as_path();
    commit(p, "a.txt", "uno\n");
    let squash = commit(p, "b.txt", "dos\n");
    assert_eq!(integrado(&GitCli, p, &squash, &tip, &base), Ok(()));
}

#[test]
fn a_squash_missing_one_hunk_is_refused() {
    let (_d, base, tip, dir) = montaje();
    let p = dir.as_path();
    let parcial = commit(p, "a.txt", "uno\n");
    assert!(integrado(&GitCli, p, &parcial, &tip, &base)
        .is_err_and(|e| e.contains("todavía no está integrado")));
}

#[test]
fn an_ancestor_tip_is_still_integrated() {
    let (_d, base, tip, dir) = montaje();
    let p = dir.as_path();
    git(p, &["checkout", "-qb", "ff", &tip]);
    git(p, &["checkout", "-q", "main"]);
    git(p, &["merge", "-q", "--no-ff", "ff", "-m", "merge"]);
    let main = git(p, &["rev-parse", "HEAD"]);
    assert_eq!(integrado(&GitCli, p, &main, &tip, &base), Ok(()));
}

#[test]
fn cherry_picked_commits_are_still_integrated() {
    let (_d, base, tip, dir) = montaje();
    let p = dir.as_path();
    for rev in [format!("{tip}~1"), tip.clone()] {
        git(p, &["cherry-pick", &rev]);
    }
    let main = git(p, &["rev-parse", "HEAD"]);
    assert_eq!(integrado(&GitCli, p, &main, &tip, &base), Ok(()));
}
