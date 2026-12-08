//! A signature survives a head that only brought the PR up to date with
//! main by combining both sides of a conflict (`relay_git::solo_combina`).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_git::{misma_fusion, GitCli};
use std::path::Path;
use std::process::Command;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn commit(dir: &Path, file: &str, text: &str, msg: &str) -> String {
    std::fs::write(dir.join(file), text).unwrap();
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", msg]);
    git(dir, &["rev-parse", "HEAD"])
}

/// (repo, signed PR head, main) where both sides changed line 2 of f.txt.
fn conflicted() -> (tempfile::TempDir, String, String) {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    git(p, &["init", "-q", "-b", "main"]);
    git(p, &["config", "user.email", "t@t"]);
    git(p, &["config", "user.name", "t"]);
    commit(p, "f.txt", "a\nb\n", "base");
    git(p, &["checkout", "-q", "-b", "pr"]);
    let signed = commit(p, "f.txt", "a\nP\n", "pr");
    git(p, &["checkout", "-q", "main"]);
    let main = commit(p, "f.txt", "a\nM\n", "main");
    git(p, &["checkout", "-q", "pr"]);
    (tmp, signed, main)
}

/// Merge main into the PR, resolve f.txt to `resolved`, return the head.
fn resolve(p: &Path, main: &str, resolved: &str) -> String {
    git(p, &["merge", "-q", main]);
    commit(p, "f.txt", resolved, "update with main")
}

#[test]
fn a_resolution_that_only_combines_both_sides_keeps_the_signature() {
    let (t, signed, main) = conflicted();
    let head = resolve(t.path(), &main, "a\nM\nP\n");
    assert!(misma_fusion(&GitCli, t.path(), &signed, &head, Some(&main)));
}

#[test]
fn a_resolution_with_a_new_line_asks_for_the_signature_again() {
    let (t, signed, main) = conflicted();
    let head = resolve(t.path(), &main, "a\nM\nP\nnew\n");
    assert!(!misma_fusion(
        &GitCli,
        t.path(),
        &signed,
        &head,
        Some(&main)
    ));
}

#[test]
fn a_new_commit_on_top_of_the_signed_head_is_not_an_update() {
    let (t, signed, main) = conflicted();
    let head = commit(t.path(), "f.txt", "a\nP\n\n", "touch");
    assert!(!misma_fusion(
        &GitCli,
        t.path(),
        &signed,
        &head,
        Some(&main)
    ));
}

#[test]
fn an_edit_to_another_file_inside_the_merge_asks_again() {
    let (t, signed, main) = conflicted();
    let p = t.path();
    git(p, &["merge", "-q", &main]);
    std::fs::write(p.join("f.txt"), "a\nM\nP\n").unwrap();
    std::fs::write(p.join("g.txt"), "sneaked\n").unwrap();
    git(p, &["add", "-A"]);
    git(p, &["commit", "-q", "-m", "update with main"]);
    let head = git(p, &["rev-parse", "HEAD"]);
    assert!(!misma_fusion(&GitCli, p, &signed, &head, Some(&main)));
}
