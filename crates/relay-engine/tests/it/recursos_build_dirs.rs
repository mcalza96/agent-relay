//! BUILD-DIRS-RASTREADOS: `remove_build_dirs` never deletes tracked files.
//!
//! A build dir holding tracked files (e.g. `.gate/.gitignore`) keeps them:
//! only untracked and ignored content goes (like `git clean -fdx`). A build
//! dir without tracked files goes entirely, as before.

#![allow(clippy::unwrap_used)]

use relay_engine::recursos::remove_build_dirs;
use std::path::Path;
use std::process::Command;

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?} failed in {}", dir.display());
}

fn git_stdout(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?} failed in {}",
        dir.display()
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A git repo with `build/.gitignore` tracked and `build/salida.bin` not.
fn repo_with_tracked_gitignore() -> tempfile::TempDir {
    let wt = tempfile::tempdir().unwrap();
    relay_core::testkit::repo::iniciar(wt.path()).unwrap();
    git(wt.path(), &["config", "user.email", "t@t"]);
    git(wt.path(), &["config", "user.name", "t"]);
    std::fs::create_dir_all(wt.path().join("build")).unwrap();
    std::fs::write(wt.path().join("build/.gitignore"), "*.bin\n").unwrap();
    git(wt.path(), &["add", "build/.gitignore"]);
    git(wt.path(), &["commit", "-m", "track gitignore"]);
    std::fs::write(wt.path().join("build/salida.bin"), b"output").unwrap();
    wt
}

#[test]
fn tracked_gitignore_survives_untracked_output_goes() {
    let wt = repo_with_tracked_gitignore();
    let removed = remove_build_dirs(wt.path(), &["build".to_string()]);
    assert_eq!(removed, vec!["build".to_string()]);
    assert!(
        wt.path().join("build/.gitignore").is_file(),
        "tracked files stay"
    );
    assert!(
        !wt.path().join("build/salida.bin").exists(),
        "untracked output goes"
    );
    assert!(
        git_stdout(wt.path(), &["status", "--porcelain"])
            .trim()
            .is_empty(),
        "the worktree stays clean"
    );
}

#[test]
fn dir_without_tracked_files_goes_entirely() {
    let wt = tempfile::tempdir().unwrap();
    relay_core::testkit::repo::iniciar(wt.path()).unwrap();
    git(wt.path(), &["config", "user.email", "t@t"]);
    git(wt.path(), &["config", "user.name", "t"]);
    std::fs::write(wt.path().join("seed.txt"), b"seed").unwrap();
    git(wt.path(), &["add", "seed.txt"]);
    git(wt.path(), &["commit", "-m", "seed"]);
    std::fs::create_dir_all(wt.path().join("build")).unwrap();
    std::fs::write(wt.path().join("build/salida.bin"), b"output").unwrap();
    let removed = remove_build_dirs(wt.path(), &["build".to_string()]);
    assert_eq!(removed, vec!["build".to_string()]);
    assert!(
        !wt.path().join("build").exists(),
        "nothing tracked: the whole dir goes"
    );
    assert!(
        git_stdout(wt.path(), &["status", "--porcelain"])
            .trim()
            .is_empty(),
        "the worktree stays clean"
    );
}

#[test]
fn outside_a_git_repo_the_whole_dir_goes() {
    let wt = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(wt.path().join("build")).unwrap();
    std::fs::write(wt.path().join("build/salida.bin"), b"output").unwrap();
    let removed = remove_build_dirs(wt.path(), &["build".to_string()]);
    assert_eq!(removed, vec!["build".to_string()]);
    assert!(!wt.path().join("build").exists());
}

/// DEV-TMPDIR: the dev's temp dir lives in its first build dir, so freeing
/// the build dirs frees what the dev left in `TMPDIR`; without a build dir
/// the dev keeps the shared temp dir.
#[test]
fn the_dev_tmpdir_goes_with_the_build_dirs() {
    let proyecto = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(proyecto.path().join(".agent-relay")).unwrap();
    std::fs::write(
        proyecto.path().join(".agent-relay/proyecto.toml"),
        "[resources]\nbuild_dirs = [\"target\"]\n",
    )
    .unwrap();
    let config = relay_config::leer(proyecto.path()).unwrap();
    let wt = tempfile::tempdir().unwrap();
    let tmp = relay_engine::recursos::dev_tmpdir(&config, wt.path()).unwrap();
    assert_eq!(tmp, wt.path().join("target/relay-tmp"));
    std::fs::write(tmp.join("salida.log"), "x").unwrap();
    assert_eq!(
        remove_build_dirs(wt.path(), &["target".to_string()]),
        ["target"]
    );
    assert!(!tmp.exists());

    let sin = relay_config::ProyectoConfig::default();
    assert_eq!(relay_engine::recursos::dev_tmpdir(&sin, wt.path()), None);
}
