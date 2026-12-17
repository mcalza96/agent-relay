//! Merge precheck (`merge_previo`) over a real git repo and a temporary
//! inbox. Replaces the Python tests of `merge_precheck.prechequear` and
//! `_falta_preview`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::testkit::github::FalsoGitHub;
use relay_engine::merge_previo::{falta_preview, prechequear, Freno, Previo};
use relay_git::arbol::GitCli;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::Command;

fn git(repo: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

struct Caso {
    _d: tempfile::TempDir,
    gestion: PathBuf,
    root: PathBuf,
    project: PathBuf,
}

/// `main` with `a.txt`; `origin/main` points at it.
fn caso() -> Caso {
    let d = tempfile::tempdir().unwrap();
    let gestion = d.path().join("gestion");
    let root = gestion.join("inbox");
    let project = d.path().join("app");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(gestion.join(".sesiones")).unwrap();
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    git(&project, &["init", "-q", "-b", "main"]);
    git(&project, &["config", "user.email", "t@t"]);
    git(&project, &["config", "user.name", "t"]);
    std::fs::write(project.join(".agent-relay/proyecto.toml"), "ui = false\n").unwrap();
    std::fs::write(project.join("a.txt"), "uno\n").unwrap();
    git(&project, &["add", "."]);
    git(&project, &["commit", "-qm", "base"]);
    let main = git(&project, &["rev-parse", "HEAD"]);
    git(&project, &["update-ref", "refs/remotes/origin/main", &main]);
    Caso {
        _d: d,
        gestion,
        root,
        project,
    }
}

/// A PR commit on a branch from `desde` writing `contenido` to `a.txt`.
fn rama(c: &Caso, desde: &str, contenido: &str) -> String {
    git(&c.project, &["checkout", "-q", "--detach", desde]);
    std::fs::write(c.project.join("a.txt"), contenido).unwrap();
    git(&c.project, &["commit", "-qam", "pr"]);
    git(&c.project, &["rev-parse", "HEAD"])
}

fn recibo(c: &Caso, head: &str, preview: bool) {
    let mut d = json!({"id": "T-1", "pr": 7, "status": "delivered", "pr_head": head,
                       "project": c.project, "commit": "c1"});
    if preview {
        d["preview"] = json!("");
    }
    std::fs::write(c.root.join(".lanzar/T-1.delivery"), d.to_string()).unwrap();
}

fn firmar(c: &Caso, head: &str) {
    std::fs::write(
        c.gestion.join(".sesiones/aprobaciones.jsonl"),
        format!("{}\n", json!({"pr": 7, "sha": head, "por": "tecnica"})),
    )
    .unwrap();
}

fn previo<'a>(c: &'a Caso, head: &'a str, forja: &'a FalsoGitHub) -> Previo<'a> {
    Previo {
        project: &c.project,
        root: &c.root,
        gestion: &c.gestion,
        pr: 7,
        head: Some(head),
        candados_ok: None,
        merge_auto: false,
        linea: None,
        git: &GitCli,
        forja,
    }
}

#[test]
fn a_pr_without_request_is_refused_first() {
    let c = caso();
    let f = FalsoGitHub::default();
    let m = prechequear(&previo(&c, "abc", &f)).unwrap();
    assert_eq!(
        m,
        Freno::Otro(
            "PR #7 sin pedido: la línea o el pedido ya no tiene entregas para mergear".into()
        )
    );
}

#[test]
fn a_missing_signature_refuses_and_a_signed_clean_pr_queues() {
    let c = caso();
    let main = git(&c.project, &["rev-parse", "main"]);
    let head = rama(&c, &main, "dos\n");
    recibo(&c, &head, true);
    let f = FalsoGitHub::default();
    let Some(Freno::Firma(m)) = prechequear(&previo(&c, &head, &f)) else {
        panic!("a missing signature is a Firma brake");
    };
    assert!(m.contains("tecnica") || m.contains("firma"), "{m}");
    firmar(&c, &head);
    assert_eq!(prechequear(&previo(&c, &head, &f)), None);
}

#[test]
fn a_text_conflict_with_main_is_refused_with_its_files() {
    let c = caso();
    let base = git(&c.project, &["rev-parse", "main"]);
    let nuevo_main = rama(&c, &base, "main cambió\n");
    git(
        &c.project,
        &["update-ref", "refs/remotes/origin/main", &nuevo_main],
    );
    let head = rama(&c, &base, "la PR cambió\n");
    recibo(&c, &head, true);
    firmar(&c, &head);
    let f = FalsoGitHub::default();
    let m = prechequear(&previo(&c, &head, &f)).unwrap();
    assert_eq!(
        m.motivo(),
        "el PR #7 atrasa origin/main con conflictos de texto (a.txt): ponla al día y vuelve a registrar"
    );
}

#[test]
fn the_preview_is_missing_only_without_the_key() {
    let c = caso();
    recibo(&c, "h", false);
    assert!(falta_preview(&c.root, 7));
    recibo(&c, "h", true);
    assert!(!falta_preview(&c.root, 7));
}
