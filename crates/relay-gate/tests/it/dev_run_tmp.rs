//! A dev-side phase run gets a temp dir outside every git tree, whatever
//! `TMPDIR` the dev carries (its worktree's build dir, #2016), and the
//! root goes away with the guard.
#![allow(clippy::expect_used)]

use relay_gate::tree::DevRunTmp;
use std::path::Path;

/// Nearest ancestor of `dir` with a `.git` entry, if any.
fn git_ancestor(dir: &Path) -> Option<&Path> {
    dir.ancestors().find(|a| a.join(".git").exists())
}

#[test]
fn dev_run_tmp_is_outside_any_tree_and_removed_on_drop() {
    let tmp = DevRunTmp::new().expect("dev run tmp");
    let dir = tmp.dir().to_path_buf();
    assert!(dir.is_dir());
    assert!(
        dir.starts_with(relay_core::fs::short_temp_dir()),
        "{} must live under the short system temp dir",
        dir.display()
    );
    assert_eq!(
        git_ancestor(&dir),
        None,
        "{} sits inside a git tree",
        dir.display()
    );
    let base = dir.parent().expect("base").to_path_buf();
    let name = base
        .file_name()
        .expect("name")
        .to_string_lossy()
        .into_owned();
    assert!(
        name.starts_with("g-"),
        "orphan sweep needs the g-<pid> name: {name}"
    );
    drop(tmp);
    assert!(!base.exists(), "the run root must go with the guard");
}
