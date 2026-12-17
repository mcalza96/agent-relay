//! The verified launch (`lanzamiento`) and the empty preview record
//! (`registro_preview`). Replaces the Python tests of `state._entry`,
//! `_binding` and `register.registrar_sin_preview`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::testkit::github::FalsoGitHub;
use relay_engine::lanzamiento::{entrada, ubicacion};
use relay_engine::registro_preview::registrar_sin_preview;
use relay_git::arbol::GitCli;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

fn git(repo: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

struct Caso {
    _d: tempfile::TempDir,
    root: PathBuf,
    project: PathBuf,
    head: String,
}

fn caso() -> Caso {
    let d = tempfile::tempdir().unwrap();
    let base = relay_core::fs::canonical(d.path()).unwrap();
    let gestion = base.join("gestion");
    let root = gestion.join("inbox");
    let project = base.join("app");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    git(&project, &["init", "-q", "-b", "main"]);
    git(&project, &["config", "user.email", "t@t"]);
    git(&project, &["config", "user.name", "t"]);
    std::fs::write(
        project.join(".agent-relay/proyecto.toml"),
        format!("gestion = '{}'\nui = false\n", gestion.display()),
    )
    .unwrap();
    std::fs::write(project.join("a.txt"), "uno\n").unwrap();
    git(&project, &["add", "."]);
    git(&project, &["commit", "-qm", "base"]);
    let main = git(&project, &["rev-parse", "HEAD"]);
    git(&project, &["checkout", "-qb", "dev/T-1"]);
    std::fs::write(project.join("a.txt"), "dos\n").unwrap();
    git(&project, &["commit", "-qam", "pr"]);
    let head = git(&project, &["rev-parse", "HEAD"]);
    git(&project, &["checkout", "-q", "main"]);
    let (dir, rama) = ubicacion(&project, "T-1");
    let lanz = json!({"id": "T-1", "project": project, "branch": rama, "base": main,
                      "directory": dir, "gestion": gestion});
    std::fs::write(root.join(".lanzar/log"), format!("{lanz}\n")).unwrap();
    let mut rec = lanz.clone();
    for (k, v) in [
        ("status", json!("delivered")),
        ("pr", json!(7)),
        ("pr_head", json!(head)),
        ("commit", json!(head)),
    ] {
        rec[k] = v;
    }
    std::fs::write(root.join(".lanzar/T-1.delivery"), rec.to_string()).unwrap();
    Caso {
        _d: d,
        root,
        project,
        head,
    }
}

fn forja(head: &str) -> FalsoGitHub {
    let pr = json!({"number": 7, "state": "open", "title": "T-1",
        "html_url": "https://github.com/o/app/pull/7",
        "base": {"ref": "main", "repo": {"full_name": "o/app"}},
        "head": {"ref": "dev/T-1", "sha": head, "repo": {"full_name": "o/app"}}});
    FalsoGitHub::default()
        .con("repo visto", Ok("o/app"))
        .con("repo view", Ok("o/app"))
        .con("api repos/o/app/pulls/7", Ok(&pr.to_string()))
}

fn recibo(c: &Caso) -> Value {
    // FUENTE-UNICA-R4: row first (batch gap-fill inside relay-log), then file.
    let base = relay_log::connect_if_present(&relay_log::ruta_db(&c.root));
    if let Ok(pid) = relay_core::ids::PedidoId::nuevo("T-1") {
        if let Ok(docs) = relay_log::mostrar_recibos(base.as_ref(), &c.root, &[pid]) {
            if let Some(Some(v)) = docs.get("T-1") {
                return v.clone();
            }
        }
    }
    serde_json::from_str(&std::fs::read_to_string(c.root.join(".lanzar/T-1.delivery")).unwrap())
        .unwrap()
}

#[test]
fn a_launch_counts_only_once_and_in_its_managed_worktree() {
    let c = caso();
    assert!(entrada(&c.root, "T-1", &GitCli).is_ok());
    assert_eq!(
        entrada(&c.root, "T-9", &GitCli).unwrap_err(),
        "pedido sin lanzamiento único registrado"
    );
    let lanz = json!({"id": "T-2", "project": c.project, "branch": "otra", "base": "x",
                      "directory": ubicacion(&c.project, "T-2").0});
    let log = std::fs::read_to_string(c.root.join(".lanzar/log")).unwrap();
    std::fs::write(c.root.join(".lanzar/log"), format!("{log}{lanz}\n")).unwrap();
    assert_eq!(
        entrada(&c.root, "T-2", &GitCli).unwrap_err(),
        "pedido sin worktree administrado verificable"
    );
}

#[test]
fn another_inbox_is_not_this_project() {
    let c = caso();
    let otro = c.root.parent().unwrap().join("otro-inbox");
    std::fs::create_dir_all(otro.join(".lanzar")).unwrap();
    std::fs::copy(c.root.join(".lanzar/log"), otro.join(".lanzar/log")).unwrap();
    assert_eq!(
        entrada(&otro, "T-1", &GitCli).unwrap_err(),
        "el buzón no corresponde al proyecto explícito"
    );
}

#[test]
fn the_empty_preview_is_recorded_with_the_observed_pr() {
    let c = caso();
    let f = forja(&c.head);
    registrar_sin_preview(&c.root, "T-1", Some(7), &GitCli, &f).unwrap();
    let r = recibo(&c);
    assert_eq!(r["preview"], Value::Null);
    assert_eq!(r["preview_current"], json!(false));
    assert_eq!(r["pr_repo"], json!("o/app"));
    assert_eq!(r["pr_branch"], json!("dev/T-1"));
}

/// CERRAR-MERGEADA-REBASADA: a merged PR whose rebased head does not
/// descend from the delivery still records the empty preview: the merge
/// commit in `origin/main` carries that head as a parent.
#[test]
fn a_merged_rebased_pr_records_the_empty_preview() {
    let c = caso();
    let base = c.project.parent().unwrap().to_path_buf();
    git(&c.project, &["checkout", "-q", "main"]);
    std::fs::write(c.project.join("a.txt"), "main\n").unwrap();
    git(&c.project, &["commit", "-qam", "main2"]);
    git(&c.project, &["checkout", "-qb", "pr-reb"]);
    std::fs::write(c.project.join("a.txt"), "dos-rebasada\n").unwrap();
    git(&c.project, &["commit", "-qam", "rebasada"]);
    let head_rebasado = git(&c.project, &["rev-parse", "HEAD"]);
    git(&c.project, &["checkout", "-q", "main"]);
    git(
        &c.project,
        &["merge", "-q", "--no-ff", "-m", "merge", "pr-reb"],
    );
    let merge_sha = git(&c.project, &["rev-parse", "HEAD"]);
    git(&base, &["init", "-q", "--bare", "origin.git"]);
    git(
        &c.project,
        &[
            "remote",
            "add",
            "origin",
            &base.join("origin.git").to_string_lossy(),
        ],
    );
    git(&c.project, &["push", "-q", "origin", "main"]);
    git(&c.project, &["fetch", "-q", "origin"]);
    let mut r = recibo(&c);
    r["pr_head"] = json!(head_rebasado);
    std::fs::write(c.root.join(".lanzar/T-1.delivery"), r.to_string()).unwrap();
    let pr = json!({"number": 7, "state": "closed", "merged": true,
        "merged_at": "2026-12-13T00:00:00Z", "merge_commit_sha": merge_sha,
        "title": "T-1", "html_url": "https://github.com/o/app/pull/7",
        "base": {"ref": "main", "repo": {"full_name": "o/app"}},
        "head": {"ref": "dev/T-1", "sha": head_rebasado,
                 "repo": {"full_name": "o/app"}}});
    let f = FalsoGitHub::default()
        .con("repo visto", Ok("o/app"))
        .con("repo view", Ok("o/app"))
        .con("api repos/o/app/pulls/7", Ok(&pr.to_string()));
    registrar_sin_preview(&c.root, "T-1", Some(7), &GitCli, &f).unwrap();
    let r = recibo(&c);
    assert_eq!(r["preview"], Value::Null);
    assert_eq!(r["pr_head"], json!(head_rebasado));
}

#[test]
fn a_real_preview_is_never_overwritten() {
    let c = caso();
    let mut r = recibo(&c);
    r["preview"] = json!("http://localhost:3000");
    std::fs::write(c.root.join(".lanzar/T-1.delivery"), r.to_string()).unwrap();
    let f = forja(&c.head);
    assert_eq!(
        registrar_sin_preview(&c.root, "T-1", Some(7), &GitCli, &f).unwrap_err(),
        "el pedido T-1 ya tiene preview real; no se pisa con --sin-preview"
    );
}

#[test]
fn a_moved_head_refuses_the_record() {
    let c = caso();
    let mut r = recibo(&c);
    r["pr_head"] = json!("0".repeat(40));
    std::fs::write(c.root.join(".lanzar/T-1.delivery"), r.to_string()).unwrap();
    let f = forja(&c.head);
    assert_eq!(
        registrar_sin_preview(&c.root, "T-1", Some(7), &GitCli, &f).unwrap_err(),
        "el head del PR cambió; el PM debe registrar-pr tras revisarlo"
    );
}
