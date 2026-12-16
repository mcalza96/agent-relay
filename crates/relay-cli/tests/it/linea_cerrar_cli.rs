//! RUST-66 tramo 3c: `relay dev_worktree cerrar --linea` is native. Replaces the
//! Python `close_line`/`_retirar_linea` doubles of `test_cierre_linea_postmerge`
//! and `test_unlock_idempotente`: real git, a bare remote, no GitHub.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};

fn relay(args: &[&str]) -> (i32, String, String) {
    match Command::new(PathBuf::from(env!("CARGO_BIN_EXE_relay")))
        .args(args)
        .output()
    {
        Ok(o) => (
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&o.stdout).to_string(),
            String::from_utf8_lossy(&o.stderr).to_string(),
        ),
        Err(e) => (-1, String::new(), e.to_string()),
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .output()
        .expect("git");
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

struct Linea {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    repo: PathBuf,
    dir: PathBuf,
}

/// An app with a bare `origin` and line `x` in its own worktree (not locked),
/// one commit ahead of main.
fn linea() -> Linea {
    let tmp = tempfile::tempdir().expect("tmp");
    let base = relay_core::fs::canonical(tmp.path()).expect("canonical");
    let (bare, repo, root) = (base.join("o.git"), base.join("app"), base.join("inbox"));
    for d in [root.join(".lineas"), root.join(".lanzar")] {
        std::fs::create_dir_all(d).expect("dir");
    }
    let s = |p: &Path| p.to_str().expect("utf8").to_string();
    git(&base, &["init", "-q", "--bare", "-b", "main", &s(&bare)]);
    git(
        &base,
        &[
            "clone",
            "-q",
            &relay_core::fs::url_git_local(&bare),
            &s(&repo),
        ],
    );
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "base"]);
    git(&repo, &["push", "-q", "origin", "HEAD:main"]);
    let dir = base.join("linea-x");
    git(&repo, &["worktree", "add", "-q", "-b", "pm/x", &s(&dir)]);
    let gitdir = git(&dir, &["rev-parse", "--absolute-git-dir"]);
    let marca = json!({"branch": "pm/x", "directory": dir});
    std::fs::write(Path::new(&gitdir).join("scrum-dev.json"), marca.to_string()).expect("marker");
    let ln = json!({"linea": "x", "project": repo, "branch": "pm/x", "directory": dir,
                    "pm": "PM-test"});
    std::fs::write(root.join(".lineas/x.json"), ln.to_string()).expect("line");
    std::fs::write(dir.join("a.txt"), "x\n").expect("file");
    git(&dir, &["add", "a.txt"]);
    git(&dir, &["commit", "-q", "-m", "trabajo"]);
    Linea {
        _tmp: tmp,
        root,
        repo,
        dir,
    }
}

impl Linea {
    /// Merge commit of the line into main, pushed.
    fn mergear(&self) -> String {
        git(&self.repo, &["checkout", "-q", "--detach", "origin/main"]);
        git(
            &self.repo,
            &["merge", "-q", "--no-ff", "-m", "merge", "pm/x"],
        );
        git(&self.repo, &["push", "-q", "origin", "HEAD:main"]);
        git(&self.repo, &["fetch", "-q", "origin"]);
        git(&self.repo, &["rev-parse", "HEAD"])
    }

    fn cerrar(&self, nombre: &str, sha: &str) -> (i32, String, String) {
        let root = self.root.to_str().expect("utf8");
        relay(&[
            "dev_worktree",
            "cerrar",
            root,
            "--linea",
            nombre,
            "--integrado",
            sha,
            "--completo",
        ])
    }
}

/// Was `test_unlock_idempotente::test_retirar_linea_sin_candado`: a merged
/// line whose worktree has no `git worktree lock` retires through the CLI;
/// the record keeps the merge and the worktree and branch go.
#[test]
fn a_merged_line_without_a_worktree_lock_retires_through_the_cli() {
    let l = linea();
    let merge = l.mergear();
    let (code, out, err) = l.cerrar("x", &merge);
    assert_eq!(code, 0, "{err}");
    let hecho: Value = serde_json::from_str(&out).expect("json");
    assert_eq!(hecho["closed"], json!(merge), "{hecho}");
    assert_eq!(hecho["cerrados"], json!([]), "{hecho}");
    assert!(!l.dir.exists(), "worktree retired");
    let ramas = git(&l.repo, &["branch", "--list", "pm/x"]);
    assert!(ramas.is_empty(), "branch retired: {ramas}");
    // FUENTE-UNICA-S8: the record lives in eventos.db.
    let registro = relay_request::lineas::leer(&l.root, "x").expect("record");
    assert_eq!(registro["closed"], json!(merge), "{registro}");
}

/// Was `test_close_line_acepta_sha_ancestro_sin_suites`: main moved past the merge.
#[test]
fn an_older_merge_sha_already_behind_main_still_closes() {
    let l = linea();
    let merge = l.mergear();
    git(&l.repo, &["commit", "-q", "--allow-empty", "-m", "later"]);
    git(&l.repo, &["push", "-q", "origin", "HEAD:main"]);
    let (code, out, err) = l.cerrar("x", &merge);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains(&merge) && !l.dir.exists(), "{out}");
}

/// Was `test_cierre_linea_postmerge::test_fallo_del_cierre_de_linea_llega_al_cli`:
/// a failed line close never exits 0.
#[test]
fn a_failed_line_close_exits_non_zero() {
    let l = linea();
    let (code, _, err) = l.cerrar("nope", &"1".repeat(40));
    assert_eq!(code, 2);
    assert!(err.contains("la línea nope no existe"), "{err}");
    let main = git(&l.repo, &["rev-parse", "main"]);
    let (code, _, err) = l.cerrar("x", &main);
    assert_eq!(code, 2, "a tip off main does not close");
    assert!(!err.is_empty());
    assert!(l.dir.exists(), "nothing retired on failure");
}

/// `cerrar_tras_merge --linea` (was `close._cerrar_merge_linea`).
fn tras_merge(l: &Linea, sha: &str) -> (i32, String) {
    let entry = json!({"id": "T-4--PM-a--004", "pm": "PM-a", "project": l.repo});
    std::fs::write(l.root.join(".lanzar/log"), format!("{entry}\n")).expect("log");
    let r = l.root.to_str().expect("utf8");
    let args = format!(
        "dev_worktree cerrar_tras_merge {r} --linea x --pedido {} --pr 7 --sha {sha}",
        entry["id"].as_str().expect("id")
    );
    let o = Command::new(env!("CARGO_BIN_EXE_relay"))
        .env("SCRUM_TEST_REPO", "1")
        .args(args.split(' '))
        .output()
        .expect("relay");
    (
        o.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&o.stderr).into(),
    )
}

#[test]
fn a_merged_line_closes_notifies_its_pm_once_and_runs_no_sweep() {
    let l = linea();
    let merge = l.mergear();
    assert_eq!(tras_merge(&l, &merge).0, 0);
    let leer = |p: PathBuf| std::fs::read_to_string(p).unwrap_or_default();
    let buzon = leer(l.root.join("PM-a.md"));
    let avisos = buzon.matches("línea x integrada: PR #7").count();
    assert_eq!(avisos, 1, "{buzon}");
    assert!(
        !l.root.join(".consumidores/barrido_maquina.log").exists(),
        "no post-merge sweep fires (SWEEP-OFF)"
    );
}

#[test]
fn a_failed_line_close_after_the_merge_names_the_close_to_run() {
    let l = linea();
    let main = git(&l.repo, &["rev-parse", "main"]);
    let (code, err) = tras_merge(&l, &main);
    let pendiente = err.contains("cierre de la línea quedó pendiente");
    assert!(
        code == 2 && pendiente && err.contains("--linea x --integrado"),
        "{err}"
    );
}
