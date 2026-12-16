//! The line half of `linea cerrar` against real repos.
//!
//! Replaces the doubles of
//! `scripts/tests/unit/worktree/test_cierre_linea_postmerge.py`.
#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

use relay_request::lineas_cierre::{decidir_cierre, verificar_integrada};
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

/// Project with origin, line `x` on `pm/x` (cycle marker) with one commit.
fn linea() -> Linea {
    let tmp = tempfile::tempdir().unwrap();
    let base = relay_core::fs::canonical(tmp.path()).unwrap();
    let (bare, repo, root) = (base.join("o.git"), base.join("app"), base.join("inbox"));
    std::fs::create_dir_all(root.join(".lineas")).unwrap();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    git(
        &base,
        &["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()],
    );
    git(
        &base,
        &[
            "clone",
            "-q",
            &relay_core::fs::url_git_local(&bare),
            repo.to_str().unwrap(),
        ],
    );
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "base"]);
    git(&repo, &["push", "-q", "origin", "HEAD:main"]);
    let dir = base.join("linea-x");
    git(
        &repo,
        &["worktree", "add", "-q", "-b", "pm/x", dir.to_str().unwrap()],
    );
    let gitdir = git(&dir, &["rev-parse", "--absolute-git-dir"]);
    std::fs::write(
        Path::new(&gitdir).join("scrum-dev.json"),
        json!({"branch": "pm/x", "directory": dir}).to_string(),
    )
    .unwrap();
    let ln = json!({"linea": "x", "project": repo, "branch": "pm/x", "directory": dir});
    std::fs::write(root.join(".lineas/x.json"), ln.to_string()).unwrap();
    std::fs::write(dir.join("a.txt"), "x\n").unwrap();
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
    fn tip(&self) -> String {
        git(&self.repo, &["rev-parse", "pm/x"])
    }
    fn recibo(&self, id: &str, datos: Value) {
        let mut d = json!({"id": id, "linea": "x", "status": "delivered"});
        d.as_object_mut()
            .unwrap()
            .extend(datos.as_object().unwrap().clone());
        std::fs::write(
            self.root.join(format!(".lanzar/{id}.delivery")),
            d.to_string(),
        )
        .unwrap();
    }
    /// Merge commit of the line into main, pushed.
    fn mergear(&self) -> String {
        git(&self.repo, &["checkout", "-q", "--detach", "origin/main"]);
        git(
            &self.repo,
            &["merge", "-q", "--no-ff", "-m", "merge pm/x", "pm/x"],
        );
        git(&self.repo, &["push", "-q", "origin", "HEAD:main"]);
        git(&self.repo, &["fetch", "-q", "origin"]);
        git(&self.repo, &["rev-parse", "HEAD"])
    }
}

/// A merged line retires and closes what its PR carried.
#[test]
fn a_merged_line_closes_its_requests_and_retires() {
    let l = linea();
    let tip = l.tip();
    l.recibo(
        "T-1--PM--001",
        json!({"linea_integrada": tip, "pr_head": tip}),
    );
    let sha = l.mergear();
    let previo = verificar_integrada(&l.root, "x", &sha, None).unwrap();
    assert_eq!(previo["pr_head"], json!(tip));
    let plan = decidir_cierre(&l.root, "x", &sha, Some(&tip), Some(&tip), &[]).unwrap();
    assert_eq!(
        plan,
        json!({"cerrar": ["T-1--PM--001"], "quedan": [], "vivos": [], "sin_retiro": false})
    );
}

/// Was `test_arbol_identico_no_aborta_y_se_comprueba_antes_de_sincronizar`:
/// a tip advanced only by a sync after the merge (same tree as the merge
/// commit) counts as integrated, and the branch stays open.
#[test]
fn a_tip_with_the_merge_tree_counts_as_integrated_and_stays_open() {
    let l = linea();
    let sha = l.mergear();
    git(&l.dir, &["merge", "-q", "--no-ff", "-m", "sync", &sha]);
    let tip = l.tip();
    assert_ne!(tip, sha);
    let previo = verificar_integrada(&l.root, "x", &sha, None).unwrap();
    assert_eq!(previo["head"], json!(tip));
    let plan = decidir_cierre(&l.root, "x", &sha, Some(&tip), None, &[]).unwrap();
    assert_eq!(plan["sin_retiro"], json!(true));
}

/// A squash leaves the same tree but is not a merge commit: refused.
#[test]
fn a_squash_is_refused() {
    let l = linea();
    git(&l.repo, &["checkout", "-q", "--detach", "origin/main"]);
    git(&l.repo, &["merge", "-q", "--squash", "pm/x"]);
    git(&l.repo, &["commit", "-q", "-m", "squash"]);
    let sha = git(&l.repo, &["rev-parse", "HEAD"]);
    let e = verificar_integrada(&l.root, "x", &sha, None).unwrap_err();
    assert!(e.starts_with("pm/x no está contenida en"), "{e}");
}

/// Was `test_linea_avanzada_no_cierra_el_recibo_y_falla`: a line that moved
/// since it was read is refused before any receipt is named for closing.
#[test]
fn a_line_that_moved_since_the_read_is_refused() {
    let l = linea();
    let leido = l.tip();
    let sha = l.mergear();
    git(&l.dir, &["commit", "-q", "--allow-empty", "-m", "avance"]);
    let e = decidir_cierre(&l.root, "x", &sha, Some(&leido), None, &[]).unwrap_err();
    assert_eq!(e, "la línea avanzó durante el cierre");
}

/// A SHA not on origin/main is refused; live requests outside the PR head
/// keep the line open.
#[test]
fn off_main_is_refused_and_live_work_keeps_the_line() {
    let l = linea();
    let tip = l.tip();
    let e = decidir_cierre(&l.root, "x", &tip, Some(&tip), None, &[]).unwrap_err();
    assert!(e.contains("no está en main"), "{e}");
    l.recibo("T-1--PM--001", json!({"linea_integrada": tip}));
    l.recibo("T-2--PM--002", json!({}));
    let sha = l.mergear();
    let vivos = [json!({"id": "T-2--PM--002"})];
    let plan = decidir_cierre(&l.root, "x", &sha, Some(&tip), Some(&tip), &vivos).unwrap();
    assert_eq!(plan["cerrar"], json!(["T-1--PM--001"]));
    assert_eq!(plan["quedan"], json!(["T-2--PM--002"]));
    assert_eq!(plan["vivos"], json!(["T-2--PM--002"]));
    assert_eq!(plan["sin_retiro"], json!(true));
}

/// FLUJO-CIERRE-WEB-MERGE criterio 1: un merge web-directo nunca escribe
/// `linea_integrada`; el commit del recibo ancestro del merge cierra igual y
/// la rama se retira.
#[test]
fn a_web_merge_without_linea_integrada_still_closes() {
    let l = linea();
    let tip = l.tip();
    l.recibo("T-9--PM--009", json!({"commit": tip, "pr_head": tip}));
    let sha = l.mergear();
    let plan = decidir_cierre(&l.root, "x", &sha, Some(&tip), Some(&tip), &[]).unwrap();
    assert_eq!(
        plan,
        json!({"cerrar": ["T-9--PM--009"], "quedan": [], "vivos": [], "sin_retiro": false})
    );
}
