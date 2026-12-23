//! A dev-side phase run gets a temp dir outside every git tree, whatever
//! `TMPDIR` the dev carries (its worktree's build dir, #2016), and the
//! root goes away with the guard. A machine-declared `tmp_dir`
//! (`[resources] tmp_dir`, TMP-DE-LA-MAQUINA) hosts the run instead when
//! the full `g-…` root stays short and outside every tree; without one
//! (or an unusable one) the short system temp dir is used as always.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_gate::tree::DevRunTmp;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

/// Serializes every `AGENT_RELAY_DIR` pin in this test binary: the
/// variable is process-wide, so parallel tests must not swap it under
/// each other (the `arbol_huerfano` sweep test shares this lock).
pub(crate) static CASA_LOCK: Mutex<()> = Mutex::new(());

/// A short fixture root straight under the short temp dir, removed on
/// drop: paths built from it keep the 60-char `g-…` budget reachable.
pub(crate) struct FixtureDir(PathBuf);

impl FixtureDir {
    pub(crate) fn new(tag: &str) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path =
            relay_core::fs::short_temp_dir().join(format!("{tag}{}-{}", std::process::id(), n));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for FixtureDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A pinned machine house (`AGENT_RELAY_DIR`) for the test's lifetime:
/// `<root>/casa/config.toml` plus a declared tmp dir at `<root>/t`.
/// Restores the previous variable (including absence) on drop.
pub(crate) struct CasaMaquina {
    _lock: MutexGuard<'static, ()>,
    root: FixtureDir,
    previous: Option<OsString>,
}

impl CasaMaquina {
    pub(crate) fn nueva() -> Self {
        let lock = CASA_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = FixtureDir::new("m");
        let casa = root.path().join("c");
        std::fs::create_dir_all(&casa).unwrap();
        std::fs::create_dir_all(root.path().join("t")).unwrap();
        let previous = std::env::var_os("AGENT_RELAY_DIR");
        std::env::set_var("AGENT_RELAY_DIR", &casa);
        Self {
            _lock: lock,
            root,
            previous,
        }
    }

    pub(crate) fn raiz(&self) -> &Path {
        self.root.path()
    }

    /// The short declared candidate under the fixture root.
    pub(crate) fn tmp_dir(&self) -> PathBuf {
        self.root.path().join("t")
    }

    /// Declares `dir` as `[resources] tmp_dir` of the pinned house.
    pub(crate) fn declarar(&self, dir: &Path) {
        let citado = dir
            .display()
            .to_string()
            .replace('\\', "\\\\")
            .replace('"', "\\\"");
        self.escribir_config(&format!("[resources]\ntmp_dir = \"{citado}\"\n"));
    }

    /// Declares the fixture's own short tmp dir.
    pub(crate) fn declarar_tmp(&self) {
        let dir = self.tmp_dir();
        self.declarar(&dir);
    }

    pub(crate) fn escribir_config(&self, texto: &str) {
        std::fs::write(self.root.path().join("c").join("config.toml"), texto).unwrap();
    }
}

impl Drop for CasaMaquina {
    fn drop(&mut self) {
        match &self.previous {
            Some(value) => std::env::set_var("AGENT_RELAY_DIR", value),
            None => std::env::remove_var("AGENT_RELAY_DIR"),
        }
    }
}

/// Nearest ancestor of `dir` with a `.git` entry, if any.
fn git_ancestor(dir: &Path) -> Option<&Path> {
    dir.ancestors().find(|a| a.join(".git").exists())
}

#[test]
fn dev_run_tmp_is_outside_any_tree_and_removed_on_drop() {
    // Pinned house without a declared tmp_dir: nothing changes (point 3).
    let _casa = CasaMaquina::nueva();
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

#[test]
fn dev_run_tmp_uses_machine_tmp_dir_when_short_and_outside_trees() {
    let casa = CasaMaquina::nueva();
    casa.declarar_tmp();
    let declarada = casa.tmp_dir();
    if declarada.as_os_str().len() + 28 > 60 {
        // The platform temp base alone busts the budget for a real `g-…`
        // name; the decision branches are covered by the tree unit tests.
        return;
    }
    let tmp = DevRunTmp::new().expect("dev run tmp");
    let dir = tmp.dir().to_path_buf();
    assert!(
        dir.starts_with(&declarada),
        "{} must live under the machine tmp_dir {}",
        dir.display(),
        declarada.display()
    );
    assert_eq!(
        git_ancestor(&dir),
        None,
        "{} sits inside a git tree",
        dir.display()
    );
    let base = dir.parent().expect("base").to_path_buf();
    drop(tmp);
    assert!(!base.exists(), "the run root must go with the guard");
}

fn assert_fallback_a_short_temp_dir() {
    let tmp = DevRunTmp::new().expect("dev run tmp");
    let dir = tmp.dir().to_path_buf();
    assert!(
        dir.starts_with(relay_core::fs::short_temp_dir()),
        "{} must fall back to the short system temp dir",
        dir.display()
    );
}

#[test]
fn dev_run_tmp_falls_back_when_machine_tmp_dir_is_unusable() {
    let casa = CasaMaquina::nueva();
    // Too long: the full `g-…` root passes the 60 chars.
    let larga = casa.raiz().join("a".repeat(30)).join("b".repeat(30));
    std::fs::create_dir_all(&larga).unwrap();
    assert!(larga.as_os_str().len() + 28 > 60);
    casa.declarar(&larga);
    assert_fallback_a_short_temp_dir();
    // Inside a repository: an ancestor carries `.git`.
    let repo = casa.raiz().join("repo");
    let en_repo = repo.join("t");
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    std::fs::create_dir_all(&en_repo).unwrap();
    casa.declarar(&en_repo);
    assert_fallback_a_short_temp_dir();
    // Nonexistent: `tmp_dir_maquina_en` already refuses it.
    casa.declarar(&casa.raiz().join("nope"));
    assert_fallback_a_short_temp_dir();
    // Undeclared: a house config without `tmp_dir`.
    casa.escribir_config("[resources]\n");
    assert_fallback_a_short_temp_dir();
}
