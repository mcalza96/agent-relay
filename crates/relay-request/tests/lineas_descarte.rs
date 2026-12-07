//! `linea descartar` against a real repo, with `gh` injected.
//!
//! Replaces the `pr_watch._gh` / `subprocess.run` patches of
//! `scripts/tests/integration/cli/test_linea_descartar.py`, which the Rust
//! discard no longer goes through.
#![allow(clippy::unwrap_used)]

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::Command;

use relay_request::lineas_descarte::descartar_linea_con;
use serde_json::{json, Value};

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

struct Linea {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    repo: PathBuf,
    dir: PathBuf,
}

/// A project on GitHub `owner/app` (push to a bare), and the line `repost`
/// with its worktree on `pm/repost`.
fn linea() -> Linea {
    let tmp = tempfile::tempdir().unwrap();
    let (repo, bare, root) = (
        tmp.path().join("app"),
        tmp.path().join("remote.git"),
        tmp.path().join("inbox"),
    );
    std::fs::create_dir_all(root.join(".lineas")).unwrap();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(&repo).unwrap();
    git(
        tmp.path(),
        &["init", "-q", "--bare", bare.to_str().unwrap()],
    );
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "base"]);
    git(
        &repo,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/owner/app.git",
        ],
    );
    git(
        &repo,
        &["config", "remote.origin.pushurl", bare.to_str().unwrap()],
    );
    let dir = tmp.path().join("linea-repost");
    git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "pm/repost",
            dir.to_str().unwrap(),
        ],
    );
    let ln = json!({"linea": "repost", "project": repo, "branch": "pm/repost", "directory": dir, "pm": "PM-test"});
    std::fs::write(root.join(".lineas/repost.json"), ln.to_string()).unwrap();
    Linea {
        _tmp: tmp,
        root,
        repo,
        dir,
    }
}

impl Linea {
    fn recibo(&self, id: &str, datos: Value) {
        let mut d = json!({"id": id, "linea": "repost", "status": "delivered"});
        d.as_object_mut()
            .unwrap()
            .extend(datos.as_object().unwrap().clone());
        std::fs::write(
            self.root.join(".lanzar").join(format!("{id}.delivery")),
            d.to_string(),
        )
        .unwrap();
    }
    fn registro(&self) -> Value {
        serde_json::from_str(
            &std::fs::read_to_string(self.root.join(".lineas/repost.json")).unwrap(),
        )
        .unwrap()
    }
    fn rama(&self) -> String {
        git(&self.repo, &["branch", "--list", "pm/repost"])
    }
}

/// `gh` double: answers the PR view with `state`, records every call and
/// fails `pr close` with `falla` when given.
fn gh_doble<'a>(
    llamadas: &'a RefCell<Vec<String>>,
    state: &'a str,
    falla: Option<&'a str>,
) -> impl Fn(&Path, &[&str]) -> Result<String, String> + 'a {
    move |_repo, args| {
        llamadas.borrow_mut().push(args.join(" "));
        match args {
            ["pr", "close", ..] => falla.map_or(Ok(String::new()), |f| Err(f.to_string())),
            ["api", "repos/owner/app/pulls/7"] => {
                Ok(json!({"state": state, "merged": false}).to_string())
            }
            _ => Ok("{}".to_string()),
        }
    }
}

/// Was `test_entregas_integradas_se_liberan_para_reintegrar_y_pr_se_cierra`.
#[test]
fn integrated_deliveries_go_back_and_the_open_pr_is_closed() {
    let l = linea();
    l.recibo(
        "T-1--PM-test--001",
        json!({"linea_integrada": "abc", "pr": 7}),
    );
    l.recibo(
        "T-2--PM-test--002",
        json!({"status": "closed", "linea_integrada": "def"}),
    );
    let llamadas = RefCell::new(vec![]);
    let gh = gh_doble(&llamadas, "open", None);
    let r = descartar_linea_con(&l.root, "repost", "reiniciar", "2026-12-07", &gh).unwrap();
    assert_eq!(r["devueltos"], json!(["T-1--PM-test--001"]));
    assert!(llamadas.borrow().contains(&"pr close 7".to_string()));
    assert!(!l.dir.exists());
    assert_eq!(l.rama(), "");
    let reg = l.registro();
    assert_eq!(reg["motivo"], json!("reiniciar"));
    assert_eq!(reg["devueltos"], json!(["T-1--PM-test--001"]));
}

/// A closed PR is not closed again.
#[test]
fn a_closed_pr_is_left_alone() {
    let l = linea();
    l.recibo(
        "T-1--PM-test--001",
        json!({"linea_integrada": "abc", "pr": 7}),
    );
    let llamadas = RefCell::new(vec![]);
    let gh = gh_doble(&llamadas, "closed", None);
    descartar_linea_con(&l.root, "repost", "m", "f", &gh).unwrap();
    assert!(!llamadas.borrow().iter().any(|c| c.starts_with("pr close")));
}

/// Was `test_falla_transporte_no_cierra_pr_ni_retira_linea_local`.
#[test]
fn a_transport_failure_on_close_retires_nothing() {
    let l = linea();
    l.recibo(
        "T-1--PM-test--001",
        json!({"linea_integrada": "abc", "pr": 7}),
    );
    let tip = git(&l.repo, &["rev-parse", "pm/repost"]);
    let llamadas = RefCell::new(vec![]);
    let gh = gh_doble(&llamadas, "open", Some("transporte interrumpido"));
    let e = descartar_linea_con(&l.root, "repost", "transporte", "f", &gh).unwrap_err();
    assert!(e.contains("transporte interrumpido"), "{e}");
    assert!(l.dir.exists());
    assert_eq!(git(&l.repo, &["rev-parse", "pm/repost"]), tip);
    assert!(l.registro().get("sha_final").is_none());
}

/// Was `test_lease_rechaza_avance_concurrente_y_conserva_estado`: the line
/// moves between the first read and the lock (here, while `gh` runs).
#[test]
fn a_line_that_moves_before_the_lock_is_kept_untouched() {
    let l = linea();
    l.recibo(
        "T-1--PM-test--001",
        json!({"linea_integrada": "abc", "pr": 7}),
    );
    let leido = git(&l.repo, &["rev-parse", "pm/repost"]);
    let dir = l.dir.clone();
    let gh = move |_repo: &Path, args: &[&str]| -> Result<String, String> {
        if args.first() == Some(&"api") {
            git(
                &dir,
                &["commit", "-q", "--allow-empty", "-m", "avance concurrente"],
            );
            return Ok(json!({"state": "closed", "merged": true}).to_string());
        }
        Ok(String::new())
    };
    let e = descartar_linea_con(&l.root, "repost", "carrera", "f", &gh).unwrap_err();
    assert_eq!(
        e,
        "la línea cambió durante el descarte; no se retiró localmente"
    );
    let ahora = git(&l.repo, &["rev-parse", "pm/repost"]);
    assert_ne!(ahora, leido);
    assert!(l.dir.exists());
    assert!(l.registro().get("sha_final").is_none());
    git(&l.repo, &["merge-base", "--is-ancestor", &leido, &ahora]);
}

/// Was `test_reintento_completa_retiro_a_medias_sin_archivar` and the retry
/// half of `test_archivo_remoto_con_sha_distinto_aborta_y_conserva_linea`:
/// a retire left half done (worktree gone, branch still there) completes on
/// the next discard, with the real tip and no archive branch.
#[test]
fn a_half_done_retire_completes_on_retry_without_archiving() {
    let l = linea();
    git(
        &l.dir,
        &["commit", "-q", "--allow-empty", "-m", "historia propia"],
    );
    let tip = git(&l.repo, &["rev-parse", "pm/repost"]);
    git(
        &l.repo,
        &["worktree", "remove", "--force", l.dir.to_str().unwrap()],
    );
    let sin_gh =
        |_: &Path, _: &[&str]| -> Result<String, String> { panic!("no PR: gh is not called") };
    let r = descartar_linea_con(&l.root, "repost", "reintento", "f", &sin_gh).unwrap();
    assert_eq!(r["linea"]["sha_final"], json!(tip));
    assert_eq!(l.rama(), "");
    assert_eq!(git(&l.repo, &["branch", "--list", "archive/*"]), "");
    let again = descartar_linea_con(&l.root, "repost", "reintento", "f", &sin_gh).unwrap();
    assert_eq!(again["linea"]["sha_final"], json!(tip));
}

/// An empty reason and an unknown line are refused before anything runs.
#[test]
fn an_empty_reason_or_unknown_line_is_refused() {
    let l = linea();
    let sin_gh = |_: &Path, _: &[&str]| -> Result<String, String> { panic!("gh is not called") };
    assert_eq!(
        descartar_linea_con(&l.root, "repost", "  ", "f", &sin_gh).unwrap_err(),
        "linea descartar exige --motivo no vacío"
    );
    assert_eq!(
        descartar_linea_con(&l.root, "otra", "m", "f", &sin_gh).unwrap_err(),
        "la línea otra no existe"
    );
    assert!(l.dir.exists());
}
