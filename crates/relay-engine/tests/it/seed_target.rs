//! TARGET-CLONADO: new dev worktrees start from a copy-on-write clone of
//! an already-compiled main tree, with equal mtimes; without a seed or
//! without copy-on-write the launch proceeds unseeded.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The copy-on-write probe compares free space around a clone: parallel
/// seeds in one directory tree would read each other's writes, so the
/// tests below serialize on this lock (production keeps the race and
/// fails open instead).
static SEED_LOCK: Mutex<()> = Mutex::new(());

fn mtime_of(path: &Path) -> std::time::SystemTime {
    std::fs::metadata(path).unwrap().modified().unwrap()
}

fn touch_old(paths: &[PathBuf]) {
    let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_577_836_860);
    for p in paths {
        let set = relay_core::fs::fijar_mtime(p, old);
        assert!(set.is_ok(), "old mtime of {}: {set:?}", p.display());
    }
}

/// A project declaring `build_dirs = ["target"]` with a compiled
/// `target/` carrying `content`.
fn project_with_target(root: &Path, content: &str) -> PathBuf {
    std::env::set_var("AGENT_RELAY_DIR", root.join(".agent-relay"));
    let project = root.join("app");
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    std::fs::write(
        project.join(".agent-relay/proyecto.toml"),
        "[resources]\nbuild_dirs = [\"target\"]\n",
    )
    .unwrap();
    std::fs::create_dir_all(project.join("target").join("sub")).unwrap();
    std::fs::write(project.join("target").join("a.txt"), content).unwrap();
    std::fs::write(project.join("target").join("sub").join("b.txt"), content).unwrap();
    touch_old(&[
        project.join("target").join("a.txt"),
        project.join("target").join("sub").join("b.txt"),
    ]);
    project
}

fn worktree_under(root: &Path) -> PathBuf {
    let wt = root.join("wt");
    std::fs::create_dir_all(&wt).unwrap();
    wt
}

/// A warm slot `n` holding `target/` with `content` (unlocked).
fn slot_with_target(project: &Path, n: usize, content: &str) -> PathBuf {
    let slot = relay_gate::tree::warm_root(project).join(n.to_string());
    std::fs::create_dir_all(slot.join("target")).unwrap();
    std::fs::write(slot.join("target").join("a.txt"), content).unwrap();
    slot
}

#[test]
fn seeded_project_starts_with_cloned_target_and_equal_mtimes() {
    let _guard = SEED_LOCK.lock().unwrap();
    let d = tempfile::tempdir().unwrap();
    let project = project_with_target(d.path(), "seed content");
    let wt = worktree_under(d.path());
    assert_eq!(relay_engine::seed::seed_build_dirs(&project, &wt), None);
    assert_eq!(
        std::fs::read_to_string(wt.join("target").join("a.txt")).unwrap(),
        "seed content"
    );
    assert_eq!(
        mtime_of(&wt.join("target").join("a.txt")),
        mtime_of(&project.join("target").join("a.txt"))
    );
    assert_eq!(
        mtime_of(&wt.join("target").join("sub").join("b.txt")),
        mtime_of(&project.join("target").join("sub").join("b.txt"))
    );
}

#[test]
fn existing_build_dir_is_never_overwritten() {
    let _guard = SEED_LOCK.lock().unwrap();
    let d = tempfile::tempdir().unwrap();
    let project = project_with_target(d.path(), "seed content");
    let wt = worktree_under(d.path());
    std::fs::create_dir_all(wt.join("target")).unwrap();
    std::fs::write(wt.join("target").join("mine.txt"), "dev work").unwrap();
    assert_eq!(relay_engine::seed::seed_build_dirs(&project, &wt), None);
    assert!(wt.join("target").join("mine.txt").is_file());
    assert!(!wt.join("target").join("a.txt").exists());
}

#[test]
fn no_seed_or_busy_checkout_proceeds_unseeded() {
    let _guard = SEED_LOCK.lock().unwrap();
    let d = tempfile::tempdir().unwrap();
    let project = d.path().join("app");
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    std::fs::write(
        project.join(".agent-relay/proyecto.toml"),
        "[resources]\nbuild_dirs = [\"target\"]\n",
    )
    .unwrap();
    let wt = worktree_under(d.path());
    let reason = relay_engine::seed::seed_build_dirs(&project, &wt).unwrap();
    assert!(reason.contains("no compiled seed"), "{reason}");
    assert!(!wt.join("target").exists());
}

#[test]
fn opt_out_skips_seeding_silently() {
    let _guard = SEED_LOCK.lock().unwrap();
    let d = tempfile::tempdir().unwrap();
    let project = project_with_target(d.path(), "seed content");
    std::fs::write(
        project.join(".agent-relay/proyecto.toml"),
        "[resources]\nbuild_dirs = [\"target\"]\nseed_build_dirs = false\n",
    )
    .unwrap();
    let wt = worktree_under(d.path());
    assert_eq!(relay_engine::seed::seed_build_dirs(&project, &wt), None);
    assert!(!wt.join("target").exists());
}

#[test]
fn local_opt_out_skips_seeding_silently() {
    let _guard = SEED_LOCK.lock().unwrap();
    let d = tempfile::tempdir().unwrap();
    let project = project_with_target(d.path(), "seed content");
    std::fs::write(
        project.join(".agent-relay/proyecto.toml"),
        "[resources]\nbuild_dirs = [\"target\"]\nseed_build_dirs = true\n",
    )
    .unwrap();
    std::fs::write(
        project.join(".agent-relay/local.toml"),
        "[resources]\nseed_build_dirs = false\n",
    )
    .unwrap();
    let wt = worktree_under(d.path());
    assert_eq!(relay_engine::seed::seed_build_dirs(&project, &wt), None);
    assert!(!wt.join("target").exists());
}

#[test]
fn dev_writes_never_touch_the_seed() {
    let _guard = SEED_LOCK.lock().unwrap();
    let d = tempfile::tempdir().unwrap();
    let project = project_with_target(d.path(), "seed content");
    let wt = worktree_under(d.path());
    assert_eq!(relay_engine::seed::seed_build_dirs(&project, &wt), None);
    std::fs::write(wt.join("target").join("a.txt"), "dev change").unwrap();
    assert_eq!(
        std::fs::read_to_string(project.join("target").join("a.txt")).unwrap(),
        "seed content"
    );
}

#[test]
fn pruning_still_frees_the_cloned_build_dir() {
    let _guard = SEED_LOCK.lock().unwrap();
    let d = tempfile::tempdir().unwrap();
    let project = project_with_target(d.path(), "seed content");
    let wt = worktree_under(d.path());
    assert_eq!(relay_engine::seed::seed_build_dirs(&project, &wt), None);
    assert!(wt.join("target").is_dir());
    assert_eq!(
        relay_engine::recursos::remove_build_dirs(&wt, &["target".to_string()]),
        vec!["target".to_string()]
    );
    assert!(!wt.join("target").exists());
}

#[test]
fn warm_slot_wins_over_the_checkout_and_stays_locked() {
    let _guard = SEED_LOCK.lock().unwrap();
    let d = tempfile::tempdir().unwrap();
    let project = project_with_target(d.path(), "from checkout");
    slot_with_target(&project, 0, "from slot");
    let wt = worktree_under(d.path());
    assert_eq!(relay_engine::seed::seed_build_dirs(&project, &wt), None);
    assert_eq!(
        std::fs::read_to_string(wt.join("target").join("a.txt")).unwrap(),
        "from slot"
    );
    // The slot guard is a real flock: held while the seed reads, free after.
    let lock_path = relay_gate::tree::warm_root(&project).join("0.lock");
    let slot = relay_gate::tree::locked_seed_slot(&project).unwrap();
    let probe = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&lock_path)
        .unwrap();
    assert!(relay_core::fs::try_acquire(&probe).is_err());
    drop(slot);
    assert!(relay_core::fs::try_acquire(&probe).is_ok());
    relay_core::fs::release(&probe).unwrap();
}

#[test]
fn locked_slot_falls_back_to_the_checkout() {
    let _guard = SEED_LOCK.lock().unwrap();
    let d = tempfile::tempdir().unwrap();
    let project = project_with_target(d.path(), "from checkout");
    slot_with_target(&project, 0, "from slot");
    let lock_path = relay_gate::tree::warm_root(&project).join("0.lock");
    let busy = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_path)
        .unwrap();
    relay_core::fs::acquire(&busy).unwrap();
    let wt = worktree_under(d.path());
    assert_eq!(relay_engine::seed::seed_build_dirs(&project, &wt), None);
    assert_eq!(
        std::fs::read_to_string(wt.join("target").join("a.txt")).unwrap(),
        "from checkout"
    );
    drop(busy);
}
