//! `integrar` and `revertir_integra` against real repos.
//!
//! Replaces `test_dw_lineas.test_tope_de_la_linea`, which lowered the Python
//! cap to 1 by patching a constant the Rust merge no longer reads.
#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

use relay_request::lineas_integra::{integrar, revertir_integra, TOPE_LINEA};
use serde_json::{json, Value};

const ID: &str = "T-1--PM-test--001";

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

/// Project with origin, line `x` on `pm/x` (cycle marker included) and a dev
/// branch `dev/T-1` whose commit adds `b.txt`.
fn linea() -> (Linea, String) {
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
    std::fs::write(repo.join("a.txt"), "base\n").unwrap();
    git(&repo, &["add", "a.txt"]);
    git(&repo, &["commit", "-q", "-m", "base"]);
    git(&repo, &["push", "-q", "origin", "HEAD:main"]);
    let dir = base.join("linea-x");
    git(
        &repo,
        &["worktree", "add", "-q", "-b", "pm/x", dir.to_str().unwrap()],
    );
    let gitdir = git(&dir, &["rev-parse", "--absolute-git-dir"]);
    let marker = json!({"branch": "pm/x", "directory": dir});
    std::fs::write(
        Path::new(&gitdir).join("scrum-dev.json"),
        marker.to_string(),
    )
    .unwrap();
    let ln = json!({"linea": "x", "project": repo, "branch": "pm/x", "directory": dir});
    std::fs::write(root.join(".lineas/x.json"), ln.to_string()).unwrap();
    git(&repo, &["checkout", "-q", "-b", "dev/T-1", "main"]);
    std::fs::write(repo.join("b.txt"), "del pedido\n").unwrap();
    git(&repo, &["add", "b.txt"]);
    git(&repo, &["commit", "-q", "-m", "T-1"]);
    let tip = git(&repo, &["rev-parse", "HEAD"]);
    git(&repo, &["checkout", "-q", "main"]);
    (
        Linea {
            _tmp: tmp,
            root,
            repo,
            dir,
        },
        tip,
    )
}

impl Linea {
    fn asunto(&self) -> String {
        git(&self.dir, &["log", "-1", "--format=%s"])
    }
    fn head(&self) -> String {
        git(&self.dir, &["rev-parse", "HEAD"])
    }
    fn tiene_b(&self) -> bool {
        self.dir.join("b.txt").is_file()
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
}

fn texto(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or_default().to_string()
}

#[test]
fn a_delivery_enters_the_line_with_a_no_ff_merge_once() {
    let (l, tip) = linea();
    let r = integrar(&l.root, "x", ID, "T-1", &tip).unwrap();
    assert_eq!(texto(&r, "accion"), "integrado");
    assert_eq!(texto(&r, "head"), l.head());
    assert_eq!(l.asunto(), format!("Integra T-1 ({ID}) en pm/x"));
    let padres = git(&l.dir, &["rev-list", "--parents", "-n", "1", "HEAD"]);
    assert_eq!(padres.split_whitespace().count(), 3, "{padres}");
    assert!(l.tiene_b());
    let otra = integrar(&l.root, "x", ID, "T-1", &tip).unwrap();
    assert_eq!(otra, json!({"head": l.head(), "accion": "ya"}));
}

#[test]
fn a_reverted_integra_comes_back_on_the_next_integrar() {
    let (l, tip) = linea();
    integrar(&l.root, "x", ID, "T-1", &tip).unwrap();
    let r = revertir_integra(&l.root, "x", ID, "T-1", "devuelto").unwrap();
    assert_eq!(texto(&r, "accion"), "revertido");
    assert_eq!(l.asunto(), format!("Revierte integra T-1 ({ID}): devuelto"));
    assert!(!l.tiene_b());
    let revert = l.head();
    let otra = revertir_integra(&l.root, "x", ID, "T-1", "devuelto").unwrap();
    assert_eq!(otra, json!({"head": revert, "accion": "ya"}));
    let vuelta = integrar(&l.root, "x", ID, "T-1", &tip).unwrap();
    assert_eq!(texto(&vuelta, "accion"), "reintegrado");
    assert_eq!(l.asunto(), format!("Reintegra T-1 ({ID}) en pm/x"));
    assert!(l.tiene_b());
}

#[test]
fn a_revert_that_conflicts_is_aborted_and_names_the_files() {
    let (l, tip) = linea();
    integrar(&l.root, "x", ID, "T-1", &tip).unwrap();
    std::fs::write(l.dir.join("b.txt"), "otro pedido lo cambió\n").unwrap();
    git(&l.dir, &["commit", "-q", "-am", "otro"]);
    let antes = l.head();
    let r = revertir_integra(&l.root, "x", ID, "T-1", "devuelto").unwrap();
    assert_eq!(r, json!({"head": antes, "conflicto": ["b.txt"]}));
    assert_eq!(l.head(), antes);
    assert_eq!(git(&l.dir, &["status", "--porcelain"]), "");
}

#[test]
fn the_cap_refuses_one_integration_past_it() {
    let (l, tip) = linea();
    for n in 0..TOPE_LINEA {
        l.recibo(
            &format!("T-{n}--PM-test--00{n}"),
            json!({"linea_integrada": "h"}),
        );
    }
    let antes = l.head();
    let error = integrar(&l.root, "x", ID, "T-1", &tip).unwrap_err();
    assert!(error.contains("tope de 5 pedidos"), "{error}");
    assert_eq!(l.head(), antes);
    l.recibo(
        "T-0--PM-test--000",
        json!({"status": "closed", "linea_integrada": "h"}),
    );
    assert!(integrar(&l.root, "x", ID, "T-1", &tip).is_ok());
}

#[test]
fn a_merge_conflict_is_left_for_the_pm() {
    let (l, tip) = linea();
    std::fs::write(l.dir.join("b.txt"), "la línea ya tenía otro b\n").unwrap();
    git(&l.dir, &["add", "b.txt"]);
    git(&l.dir, &["commit", "-q", "-m", "otro b"]);
    let error = integrar(&l.root, "x", ID, "T-1", &tip).unwrap_err();
    assert!(
        error.starts_with("conflicto al integrar en pm/x"),
        "{error}"
    );
}

#[test]
fn nothing_to_revert_without_a_line_or_an_own_integra() {
    let (l, tip) = linea();
    let nada = json!({"head": null});
    assert_eq!(revertir_integra(&l.root, "", ID, "", "m").unwrap(), nada);
    assert_eq!(revertir_integra(&l.root, "y", ID, "", "m").unwrap(), nada);
    integrar(&l.root, "x", ID, "T-1", &tip).unwrap();
    let otro = "T-9--PM-test--009";
    assert_eq!(revertir_integra(&l.root, "x", otro, "", "m").unwrap(), nada);
    let sin_worktree = integrar(&l.root, "y", ID, "T-1", &tip).unwrap_err();
    assert_eq!(
        sin_worktree,
        "la línea y ya no tiene worktree: no se integra"
    );
    let _ = &l.repo;
}
