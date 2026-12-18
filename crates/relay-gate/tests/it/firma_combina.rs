//! A signature survives a head that only brought the PR up to date with
//! main by combining both sides of a conflict (`relay_git::solo_combina`).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::testkit::repo::git::correr as git;
use relay_core::testkit::repo::Repo;
use relay_git::{misma_fusion, GitCli};
use std::path::Path;
use std::process::Command;

fn commit(dir: &Path, file: &str, text: &str, msg: &str) -> String {
    relay_core::testkit::repo::git::cometer(dir, file, text, msg).unwrap()
}

/// (repo, signed PR head, main) where both sides changed line 2 of f.txt.
fn conflicted() -> (Repo, String, String) {
    let r = Repo::nuevo().unwrap();
    let p = r.app();
    commit(p, "f.txt", "a\nb\n", "base");
    git(p, &["checkout", "-q", "-b", "pr"]);
    let signed = commit(p, "f.txt", "a\nP\n", "pr");
    git(p, &["checkout", "-q", "main"]);
    let main = commit(p, "f.txt", "a\nM\n", "main");
    git(p, &["checkout", "-q", "pr"]);
    (r, signed, main)
}

/// Merge main into the PR (expected to conflict), resolve f.txt to
/// `resolved`, return the head.
fn resolve(p: &Path, main: &str, resolved: &str) -> String {
    let _ = Command::new("git")
        .arg("-C")
        .arg(p)
        .args(["merge", "-q", main])
        .output();
    commit(p, "f.txt", resolved, "update with main")
}

#[test]
fn a_resolution_that_only_combines_both_sides_keeps_the_signature() {
    let (t, signed, main) = conflicted();
    let head = resolve(t.app(), &main, "a\nM\nP\n");
    assert!(misma_fusion(&GitCli, t.app(), &signed, &head, Some(&main)));
}

#[test]
fn a_resolution_with_a_new_line_asks_for_the_signature_again() {
    let (t, signed, main) = conflicted();
    let head = resolve(t.app(), &main, "a\nM\nP\nnew\n");
    assert!(!misma_fusion(
        &GitCli,
        t.app(),
        &signed,
        &head,
        Some(&main)
    ));
}

#[test]
fn a_new_commit_on_top_of_the_signed_head_is_not_an_update() {
    let (t, signed, main) = conflicted();
    let head = commit(t.app(), "f.txt", "a\nP\n\n", "touch");
    assert!(!misma_fusion(
        &GitCli,
        t.app(),
        &signed,
        &head,
        Some(&main)
    ));
}

#[test]
fn an_edit_to_another_file_inside_the_merge_asks_again() {
    let (t, signed, main) = conflicted();
    let p = t.app();
    let _ = Command::new("git")
        .arg("-C")
        .arg(p)
        .args(["merge", "-q", &main])
        .output();
    std::fs::write(p.join("f.txt"), "a\nM\nP\n").unwrap();
    std::fs::write(p.join("g.txt"), "sneaked\n").unwrap();
    git(p, &["add", "-A"]);
    git(p, &["commit", "-q", "-m", "update with main"]);
    let head = git(p, &["rev-parse", "HEAD"]);
    assert!(!misma_fusion(&GitCli, p, &signed, &head, Some(&main)));
}
