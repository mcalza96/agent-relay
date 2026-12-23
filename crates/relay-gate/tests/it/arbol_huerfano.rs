//! Orphan temporary trees of dead gate processes (GATE-ARBOL-HUERFANO):
//! the sweep at the start of the next run retires them; a live pid's tree
//! and a name outside the pattern stay intact.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_gate::tree::{run, Setup};
use relay_git::arbol::Git;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Git location env inherited from the gate's own tree (M-4921): inside the
/// gate this test runs under a temporary worktree whose `GIT_DIR` &c. point
/// at the gate's repo, so every fixture `git` must drop them and always run
/// with `-C` on the fixture repo in the tempdir.
const INHERITED_GIT_ENV: [&str; 4] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
];

fn git_command(dir: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(dir);
    for var in INHERITED_GIT_ENV {
        cmd.env_remove(var);
    }
    cmd
}

/// `relay_git` seam for `run`: same CLI as `GitCli`, minus inherited env.
struct CleanGit;

impl Git for CleanGit {
    fn correr(&self, repo: &Path, args: &[&str]) -> Result<String, relay_git::Error> {
        self.correr_con_env(repo, args, &[])
    }

    fn correr_con_env(
        &self,
        repo: &Path,
        args: &[&str],
        env: &[(&str, &str)],
    ) -> Result<String, relay_git::Error> {
        let salida = git_command(repo)
            .args(args)
            .envs(env.iter().copied())
            .envs(relay_core::entorno::SESSION_NO_EDITOR)
            .output()
            .map_err(|e| relay_git::Error::Git {
                args: args.join(" "),
                detalle: e.to_string(),
            })?;
        if !salida.status.success() {
            return Err(relay_git::Error::Git {
                args: args.join(" "),
                detalle: String::from_utf8_lossy(&salida.stderr).trim().to_string(),
            });
        }
        Ok(String::from_utf8_lossy(&salida.stdout).trim().to_string())
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = git_command(dir).args(args).output().unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// Regression guard (M-4942): the old helper ran `git config` without `-C`
/// under an inherited `GIT_DIR`, stamping `user.name=t` / `user.email=t@t`
/// into the REAL repo's `.git/config`. If the harness left a `GIT_DIR`
/// pointing outside the fixture, snapshot its `config`; the sweep must
/// leave it byte-identical.
fn snapshot_inherited_git_config() -> Option<(PathBuf, String)> {
    let dir = std::env::var_os("GIT_DIR").map(PathBuf::from)?;
    let cfg = Path::new(&dir).join("config");
    std::fs::read_to_string(&cfg).ok().map(|antes| (cfg, antes))
}

fn assert_inherited_git_config_untouched(testigo: &Option<(PathBuf, String)>) {
    if let Some((cfg, antes)) = testigo {
        let ahora = std::fs::read_to_string(cfg).unwrap_or_default();
        assert_eq!(
            ahora,
            *antes,
            "inherited GIT_DIR config {} changed (M-4942)",
            cfg.display()
        );
    }
}

fn repo() -> (tempfile::TempDir, tempfile::TempDir, PathBuf, String) {
    let root = tempfile::tempdir().unwrap();
    let gestion = tempfile::tempdir().unwrap();
    let project = root.path().join("app");
    std::fs::create_dir_all(&project).unwrap();
    git(&project, &["init", "-q", "-b", "main"]);
    git(&project, &["config", "user.email", "t@t"]);
    git(&project, &["config", "user.name", "t"]);
    std::fs::write(project.join("hola.txt"), "hola\n").unwrap();
    git(&project, &["add", "."]);
    git(&project, &["commit", "-q", "-m", "base"]);
    let head = git(&project, &["rev-parse", "HEAD"]);
    (root, gestion, project, head)
}

fn setup(project: &Path, gestion: &Path, tip: &str) -> Setup {
    Setup {
        project: project.to_path_buf(),
        gestion: gestion.to_path_buf(),
        tool: project.to_path_buf(),
        tip: tip.to_string(),
        phases: vec!["true".to_string()],
        junit: vec![],
        known_failures: None,
        extra: BTreeMap::new(),
        state: Default::default(),
        timeout_s: 60.0,
        test_max_s: 10.0,
        failures_max: 50.0,
        clean_junit: false,
        disco: Default::default(),
    }
}

/// A child kept alive while the fixture is built: a parallel test's sweep
/// then skips the tree (live pid), instead of deleting it mid-`add`. The
/// dead test kills and reaps it right before its own run sweeps.
fn live_child() -> std::process::Child {
    Command::new("sleep").arg("30").spawn().unwrap()
}

fn tag() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{nanos}-{n}")
}

#[test]
fn dead_pid_registered_worktree_disappears_on_next_run() {
    let testigo = snapshot_inherited_git_config();
    let (_root, gestion, project, head) = repo();
    let mut holder = live_child();
    let orphan = std::env::temp_dir().join(format!("g-{}-{}", holder.id(), tag()));
    std::fs::create_dir_all(&orphan).unwrap();
    git(
        &project,
        &[
            "worktree",
            "add",
            "--detach",
            &orphan.display().to_string(),
            &head,
        ],
    );
    std::fs::create_dir_all(orphan.join("target")).unwrap();
    std::fs::write(orphan.join("target/datos.bin"), b"x").unwrap();
    let name = orphan.file_name().unwrap().to_string_lossy().into_owned();
    assert!(
        git(&project, &["worktree", "list"]).contains(&name),
        "fixture registered before the sweep"
    );
    holder.kill().unwrap();
    holder.wait().unwrap();

    run(&setup(&project, gestion.path(), &head), &CleanGit, true).unwrap();

    assert!(!orphan.exists(), "the dead pid's tree is gone");
    assert!(
        !git(&project, &["worktree", "list"]).contains(&name),
        "and so is its git worktree list entry"
    );
    assert_inherited_git_config_untouched(&testigo);
}

#[test]
fn live_pid_tree_stays_intact() {
    let (_root, gestion, project, head) = repo();
    let live = std::env::temp_dir().join(format!("g-{}-{}", std::process::id(), tag()));
    std::fs::create_dir_all(&live).unwrap();
    std::fs::write(live.join("marca.txt"), "vivo").unwrap();

    run(&setup(&project, gestion.path(), &head), &CleanGit, true).unwrap();

    assert_eq!(
        std::fs::read_to_string(live.join("marca.txt")).unwrap(),
        "vivo",
        "a live pid's tree is never touched"
    );
    std::fs::remove_dir_all(&live).unwrap();
}

#[test]
fn foreign_names_stay_intact() {
    let (_root, gestion, project, head) = repo();
    // Outside the pattern, and with an unreadable pid: doubt spares both.
    let unreadable = std::env::temp_dir().join(format!("g-sin-numero-{}", tag()));
    let plain = std::env::temp_dir().join(format!("otro-arbol-{}", tag()));
    for dir in [&unreadable, &plain] {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("marca.txt"), "quieto").unwrap();
    }

    run(&setup(&project, gestion.path(), &head), &CleanGit, true).unwrap();

    for dir in [&unreadable, &plain] {
        assert_eq!(
            std::fs::read_to_string(dir.join("marca.txt")).unwrap(),
            "quieto",
            "{} stays intact",
            dir.display()
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// TMP-DE-LA-MAQUINA point 2: the sweep also scans the machine-declared
/// `tmp_dir`, where `DevRunTmp` roots are now born: the dead pid's tree
/// there is retired, the live pid's stays.
#[test]
fn orphan_in_machine_tmp_dir_is_swept_live_one_stays() {
    let (_root, gestion, project, head) = repo();
    let casa = crate::dev_run_tmp::CasaMaquina::nueva();
    casa.declarar_tmp();
    let tmp_dir = casa.tmp_dir();
    let mut holder = live_child();
    let dead = tmp_dir.join(format!("g-{}-{}", holder.id(), tag()));
    let live = tmp_dir.join(format!("g-{}-{}", std::process::id(), tag()));
    for dir in [&dead, &live] {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("marca.txt"), "x").unwrap();
    }
    holder.kill().unwrap();
    holder.wait().unwrap();

    run(&setup(&project, gestion.path(), &head), &CleanGit, true).unwrap();

    assert!(!dead.exists(), "the dead pid's tree in tmp_dir is gone");
    assert_eq!(
        std::fs::read_to_string(live.join("marca.txt")).unwrap_or_default(),
        "x",
        "a live pid's tree in tmp_dir is never touched"
    );
    std::fs::remove_dir_all(&live).unwrap();
}
