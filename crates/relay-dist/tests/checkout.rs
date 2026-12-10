//! Fast-forward of the main checkout for `skill_al_dia --forzar`.
//!
//! A manual merge leaves the shared checkout behind `origin/main`; `--forzar`
//! brings it there with `git merge --ff-only` only. The matrix below pins
//! the hard rule: a dirty checkout, another branch or a diverged history
//! refuses with a notice and stays untouched.

#![allow(clippy::expect_used)]
#![allow(clippy::unwrap_used)]

use relay_dist::checkout::{advance, attend, Outcome};
use relay_git::arbol::{FalsoGit, GitCli};
use serde_json::json;
use std::path::Path;

const HEAD: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const REMOTE: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn behind_clean_on_main() -> FalsoGit {
    FalsoGit::default()
        .con("fetch origin main", Ok(""))
        .con("rev-parse refs/remotes/origin/main", Ok(REMOTE))
        .con("rev-parse HEAD", Ok(HEAD))
        .con("rev-parse --abbrev-ref HEAD", Ok("main"))
        .con("status --porcelain --untracked-files=no", Ok(""))
        .con(
            &format!("merge --ff-only {REMOTE}"),
            Ok("Updating aaaaaaaa..bbbbbbbb"),
        )
}

fn head_of(repo: &Path, rev: &str) -> String {
    relay_core::testkit::git::commit(repo, rev).expect("rev-parse")
}

fn run_git(repo: &Path, args: &[&str]) {
    std::fs::create_dir_all(repo).expect("mkdir");
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Behind, clean and on main: advances to `origin/main`.
#[test]
fn behind_checkout_advances_to_origin_main() {
    let outcome = advance(&behind_clean_on_main(), Path::new("/repo")).expect("advances");
    assert_eq!(outcome, Outcome::Advanced(REMOTE.to_string()));
}

/// Already there: nothing moves, no merge attempted.
#[test]
fn current_checkout_stays_put() {
    let git = FalsoGit::default()
        .con("fetch origin main", Ok(""))
        .con("rev-parse refs/remotes/origin/main", Ok(REMOTE))
        .con("rev-parse HEAD", Ok(REMOTE));
    assert_eq!(advance(&git, Path::new("/repo")), Ok(Outcome::Current));
}

/// Dirty checkout: refuses and never reaches the merge.
#[test]
fn dirty_checkout_refuses_without_merging() {
    let git = FalsoGit::default()
        .con("fetch origin main", Ok(""))
        .con("rev-parse refs/remotes/origin/main", Ok(REMOTE))
        .con("rev-parse HEAD", Ok(HEAD))
        .con("rev-parse --abbrev-ref HEAD", Ok("main"))
        .con(
            "status --porcelain --untracked-files=no",
            Ok(" M tracked.txt"),
        );
    let err = advance(&git, Path::new("/repo")).expect_err("dirty refuses");
    assert!(err.contains("cambios sin commit"), "{err}");
}

/// Another branch: refuses instead of merging main into it.
#[test]
fn other_branch_refuses_without_merging() {
    let git = FalsoGit::default()
        .con("fetch origin main", Ok(""))
        .con("rev-parse refs/remotes/origin/main", Ok(REMOTE))
        .con("rev-parse HEAD", Ok(HEAD))
        .con("rev-parse --abbrev-ref HEAD", Ok("dev/T-1"));
    let err = advance(&git, Path::new("/repo")).expect_err("other branch refuses");
    assert!(err.contains("otra rama (dev/T-1)"), "{err}");
}

/// Diverged history: `merge --ff-only` fails, the error names the target.
#[test]
fn diverged_checkout_refuses_without_moving() {
    let git = FalsoGit::default()
        .con("fetch origin main", Ok(""))
        .con("rev-parse refs/remotes/origin/main", Ok(REMOTE))
        .con("rev-parse HEAD", Ok(HEAD))
        .con("rev-parse --abbrev-ref HEAD", Ok("main"))
        .con("status --porcelain --untracked-files=no", Ok(""))
        .con(
            &format!("merge --ff-only {REMOTE}"),
            Err("fatal: Not possible to fast-forward, aborting."),
        );
    let err = advance(&git, Path::new("/repo")).expect_err("diverged refuses");
    assert!(err.contains(&REMOTE[..12]), "{err}");
}

/// Offline: a failed fetch refuses before touching anything.
#[test]
fn failed_fetch_refuses_without_touching() {
    let git = FalsoGit::default().con("fetch origin main", Err("Could not resolve host"));
    let err = advance(&git, Path::new("/repo")).expect_err("offline refuses");
    assert!(err.contains("fetch de origin/main falló"), "{err}");
}

/// Real repos: a checkout behind its origin ends at `origin/main`.
#[test]
fn real_behind_checkout_ends_at_origin_main() {
    let base = tempfile::tempdir().expect("tempdir");
    let origin = base.path().join("origin");
    let seed = base.path().join("seed");
    let checkout = base.path().join("checkout");
    run_git(&origin, &["init", "-q", "--bare", "-b", "main"]);
    relay_core::testkit::git::init(&seed, "f.txt", "one\n").expect("init");
    run_git(
        &seed,
        &["remote", "add", "origin", &origin.to_string_lossy()],
    );
    run_git(&seed, &["push", "-q", "origin", "main"]);
    run_git(
        base.path(),
        &[
            "clone",
            "-q",
            &origin.to_string_lossy(),
            &checkout.to_string_lossy(),
        ],
    );
    relay_core::testkit::git::cometer(&seed, "f.txt", "one\ntwo\n", "second").expect("cometer");
    run_git(&seed, &["push", "-q", "origin", "main"]);
    run_git(&checkout, &["fetch", "-q", "origin"]);
    let remote = head_of(&checkout, "origin/main");
    assert_ne!(head_of(&checkout, "HEAD"), remote, "checkout starts behind");

    let outcome = advance(&GitCli, &checkout).expect("advances");
    assert_eq!(outcome, Outcome::Advanced(remote.clone()));
    assert_eq!(head_of(&checkout, "HEAD"), remote);
}

/// Real repos: a dirty checkout stays exactly where it was.
#[test]
fn real_dirty_checkout_stays_untouched() {
    let base = tempfile::tempdir().expect("tempdir");
    let origin = base.path().join("origin");
    let seed = base.path().join("seed");
    let checkout = base.path().join("checkout");
    run_git(&origin, &["init", "-q", "--bare", "-b", "main"]);
    relay_core::testkit::git::init(&seed, "f.txt", "one\n").expect("init");
    run_git(
        &seed,
        &["remote", "add", "origin", &origin.to_string_lossy()],
    );
    run_git(&seed, &["push", "-q", "origin", "main"]);
    run_git(
        base.path(),
        &[
            "clone",
            "-q",
            &origin.to_string_lossy(),
            &checkout.to_string_lossy(),
        ],
    );
    relay_core::testkit::git::cometer(&seed, "f.txt", "one\ntwo\n", "second").expect("cometer");
    run_git(&seed, &["push", "-q", "origin", "main"]);
    let before = head_of(&checkout, "HEAD");
    std::fs::write(checkout.join("f.txt"), "local edit\n").expect("dirty the tree");

    let err = advance(&GitCli, &checkout).expect_err("dirty refuses");
    assert!(err.contains("cambios sin commit"), "{err}");
    assert_eq!(head_of(&checkout, "HEAD"), before, "head did not move");
}

/// The bridge op answers the advance over real repos.
#[test]
fn bridge_op_reports_the_advance() {
    let base = tempfile::tempdir().expect("tempdir");
    let origin = base.path().join("origin");
    let seed = base.path().join("seed");
    let checkout = base.path().join("checkout");
    run_git(&origin, &["init", "-q", "--bare", "-b", "main"]);
    relay_core::testkit::git::init(&seed, "f.txt", "one\n").expect("init");
    run_git(
        &seed,
        &["remote", "add", "origin", &origin.to_string_lossy()],
    );
    run_git(&seed, &["push", "-q", "origin", "main"]);
    run_git(
        base.path(),
        &[
            "clone",
            "-q",
            &origin.to_string_lossy(),
            &checkout.to_string_lossy(),
        ],
    );
    relay_core::testkit::git::cometer(&seed, "f.txt", "one\ntwo\n", "second").expect("cometer");
    run_git(&seed, &["push", "-q", "origin", "main"]);
    run_git(&checkout, &["fetch", "-q", "origin"]);

    let out = attend(&json!({"project": checkout.to_string_lossy()})).expect("bridge answers");
    let remote = head_of(&checkout, "origin/main");
    assert_eq!(
        out.get("advance").and_then(|v| v.as_str()),
        Some(remote.as_str())
    );
    assert_eq!(out.get("notice"), Some(&serde_json::Value::Null));

    let again = attend(&json!({"project": checkout.to_string_lossy()})).expect("bridge answers");
    assert_eq!(again.get("advance"), Some(&serde_json::Value::Null));
    assert_eq!(again.get("notice"), Some(&serde_json::Value::Null));
}

/// The bridge op names a usage error instead of running git.
#[test]
fn bridge_op_without_project_is_a_usage_error() {
    assert!(attend(&json!({})).is_err());
}
