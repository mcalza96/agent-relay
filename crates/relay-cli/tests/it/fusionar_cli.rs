//! `relay dev_worktree fusionar` refuses a PR that deletes an assertion
//! without `--candados-ok` before the chain: no F, no gate row, no push
//! (MERGE-RAPIDO, was `close._ejecutar_merge` calling `_candados_borrados`).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;
use std::process::Command;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn commit(dir: &Path, body: &str) -> String {
    std::fs::create_dir_all(dir.join("tests")).unwrap();
    std::fs::write(dir.join("tests/test_a.py"), body).unwrap();
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "t"]);
    git(dir, &["rev-parse", "HEAD"])
}

#[test]
fn a_deleted_assertion_without_reason_refuses_before_the_gate() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("app");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    let main = commit(
        &repo,
        "def test_a(self):\n    self.assertTrue(1)\n    self.assertTrue(2)\n",
    );
    git(&repo, &["update-ref", "refs/remotes/origin/main", &main]);
    let head = commit(&repo, "def test_a(self):\n    self.assertTrue(1)\n");
    let refs_before = git(&repo, &["for-each-ref"]);
    let count_before = git(&repo, &["rev-list", "--all", "--count"]);
    let out = Command::new(env!("CARGO_BIN_EXE_relay"))
        .args(["dev_worktree", "fusionar", "x", "--project"])
        .arg(&repo)
        .args(["--pr", "1", "--head", &head, "--base", &main])
        .env("HOME", tmp.path())
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "{err}");
    assert!(err.starts_with("error: candados: el PR borra"), "{err}");
    assert_eq!(
        git(&repo, &["rev-parse", "origin/main"]),
        main,
        "nothing pushed"
    );
    assert_eq!(
        git(&repo, &["for-each-ref"]),
        refs_before,
        "refusal before the chain writes no ref"
    );
    assert_eq!(
        git(&repo, &["rev-list", "--all", "--count"]),
        count_before,
        "refusal before the chain writes no commit"
    );
    assert_eq!(
        git(&repo, &["status", "--porcelain"]),
        "",
        "refusal leaves the worktree untouched"
    );
}
