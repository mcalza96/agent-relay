//! Worktree removal (`relay_git::worktree::remove`) over a real repository.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_core::testkit::repo::Repo;
use relay_git::GitCli;

/// A locked worktree with uncommitted work goes; its branch stays.
#[test]
fn a_locked_dirty_worktree_is_removed_and_its_branch_survives() {
    let repo = Repo::new().unwrap();
    let wt = repo.base().join("wt-sup-1");
    let path = wt.to_string_lossy().into_owned();
    repo.git(&["worktree", "add", "-q", "-b", "dev/SUP-1", &path, "main"])
        .unwrap();
    repo.git(&["worktree", "lock", &path]).unwrap();
    std::fs::write(wt.join("cambio.txt"), "x").unwrap();

    relay_git::worktree::remove(&GitCli, repo.app(), &wt).unwrap();

    assert!(!wt.exists());
    let listed = repo.git(&["worktree", "list", "--porcelain"]).unwrap();
    assert!(!listed.contains("wt-sup-1"), "{listed}");
    let branches = repo
        .git(&["branch", "--list", "--format=%(refname:short)"])
        .unwrap();
    assert!(branches.lines().any(|b| b == "dev/SUP-1"), "{branches}");
}
