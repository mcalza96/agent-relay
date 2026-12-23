//! Free-disk guard of the gate (GATE-DISCO-AISLADO): the measurement is
//! injected by the setup, so the refusal is testable without reading the
//! host disk and the phases run when it is above the floor.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_gate::tree::{run, Disco, Setup};
use relay_git::arbol::Git;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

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

/// A phase that leaves `marker` behind: proof the run reached the phases.
fn setup(project: &Path, gestion: &Path, tip: &str, disco: Disco, marker: &Path) -> Setup {
    Setup {
        project: project.to_path_buf(),
        gestion: gestion.to_path_buf(),
        tool: project.to_path_buf(),
        tip: tip.to_string(),
        phases: vec![format!(
            "touch {}",
            relay_core::testkit::bin::shell_path(marker)
        )],
        junit: vec![],
        known_failures: None,
        extra: BTreeMap::new(),
        state: Default::default(),
        timeout_s: 60.0,
        test_max_s: 10.0,
        failures_max: 50.0,
        clean_junit: false,
        disco,
    }
}

#[test]
fn below_the_floor_rejects_with_the_message_before_compiling() {
    let (root, gestion, project, head) = repo();
    let marker = root.path().join("corrida.txt");
    let s = setup(
        &project,
        gestion.path(),
        &head,
        Disco::Fija {
            libre_gb: 5.0,
            min_gb: 20.0,
        },
        &marker,
    );
    let err = run(&s, &CleanGit, true).unwrap_err();
    // GATE-DISCO-SE-REINTENTA: the refusal is its own typed error, told
    // apart without reading its text, and it carries the numbers.
    assert!(
        matches!(
            &err,
            relay_gate::Error::DiscoBajo {
                libre_gb,
                min_gb,
                ..
            } if *libre_gb == 5.0 && *min_gb == 20.0
        ),
        "{err:?}"
    );
    let err = err.to_string();
    assert!(
        err.contains("disco bajo en ")
            && err.contains(": 5.0 GB libres < 20 GB, el gate no compila sin espacio"),
        "{err}"
    );
    assert!(!marker.exists(), "the guard rejected before compiling");
}

#[test]
fn above_the_floor_runs_the_phases() {
    let (root, gestion, project, head) = repo();
    let marker = root.path().join("corrida.txt");
    let s = setup(
        &project,
        gestion.path(),
        &head,
        Disco::Fija {
            libre_gb: 100.0,
            min_gb: 20.0,
        },
        &marker,
    );
    let ran = run(&s, &CleanGit, true).unwrap();
    assert_eq!(ran.run.code, 0, "{}", ran.run.output);
    assert_eq!(ran.run.timings.len(), 1);
    assert!(marker.exists(), "the phase ran");
}

#[test]
fn the_unset_measurement_never_reads_the_host() {
    // GATE-DISCO-AISLADO: the suite builds most setups without naming the
    // disk. If `Default` went back to `Maquina`, every one of them would read
    // the host again; `es_maquina` is false for the injected form whatever
    // the host has free, so this assertion does not depend on the machine.
    let disco = Disco::default();
    assert!(!disco.es_maquina(), "the default must not measure the host");
    assert!(
        disco.alcanza(Path::new("/")),
        "an unset measurement never refuses"
    );
}

#[test]
fn the_injected_measurement_uses_its_own_values() {
    // The host may have any free space: `Fija` must report exactly what was
    // injected, so a test below the floor stays below it and a test above it
    // stays above it, and the low-disk relief never runs for a test.
    let bajo = Disco::Fija {
        libre_gb: 1.0,
        min_gb: 20.0,
    };
    assert_eq!(bajo.libre_gb(Path::new("/")), 1.0);
    assert_eq!(bajo.min_gb(), 20.0);
    assert!(!bajo.alcanza(Path::new("/")));
    assert!(!bajo.es_maquina(), "no relief for an injected measurement");
    let alto = Disco::Fija {
        libre_gb: 100.0,
        min_gb: 20.0,
    };
    assert!(alto.alcanza(Path::new("/")));
}

#[test]
fn the_guard_measures_where_the_build_lands() {
    // #2004: a configured target on another volume is what gets measured,
    // not the temp dir; without one the temp root is, and a target not yet
    // created is measured on its nearest existing ancestor.
    let tmp = tempfile::tempdir().expect("tempdir");
    let temp = tmp.path().join("t");
    std::fs::create_dir_all(&temp).expect("temp");
    let grande = tmp.path().join("grande");
    std::fs::create_dir_all(&grande).expect("grande");
    let declarado = grande.join("target").display().to_string();
    assert_eq!(
        relay_gate::tree::donde_compila(None, None, Some(&declarado), &temp),
        grande,
        "declared target, not yet created: its existing parent"
    );
    assert_eq!(
        relay_gate::tree::donde_compila(None, None, None, &temp),
        temp,
        "no target configured: the temp root"
    );
    let usuario = tmp.path().display().to_string();
    assert_eq!(
        relay_gate::tree::donde_compila(Some(&usuario), None, Some(&declarado), &temp),
        tmp.path(),
        "the user's own value wins"
    );
}
