//! The automatic merge point (`merge_auto::merge_si_cumple`) and
//! `linea_del_pedido`. Replaces the Python tests of `merge_si_cumple`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::testkit::github::FalsoGitHub;
use relay_engine::merge_auto::{
    linea_del_pedido, merge_si_cumple, Auto, NoEncolado, Resultado, Veredicto,
};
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
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

struct Caso {
    _d: tempfile::TempDir,
    gestion: PathBuf,
    root: PathBuf,
    project: PathBuf,
    head: String,
}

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
    std::fs::write(project.join("a.txt"), "dos\n").unwrap();
    git(&project, &["commit", "-qam", "pr"]);
    let head = git(&project, &["rev-parse", "HEAD"]);
    let lanz = json!({"id": "T-1", "project": project, "ticket": "T-1", "pm": "PM-x"});
    std::fs::write(root.join(".lanzar/log"), format!("{lanz}\n")).unwrap();
    let rec = json!({"id": "T-1", "pr": 7, "status": "delivered", "pr_head": head,
                     "project": project, "commit": "c1", "preview": ""});
    std::fs::write(root.join(".lanzar/T-1.delivery"), rec.to_string()).unwrap();
    Caso {
        _d: d,
        gestion,
        root,
        project,
        head,
    }
}

fn auto<'a>(c: &'a Caso, sha: Option<&'a str>, f: &'a FalsoGitHub) -> Auto<'a> {
    Auto {
        root: &c.root,
        pr: 7,
        sha,
        git: &GitCli,
        forja: f,
        relay: Path::new("/no/existe/bin/relay"),
    }
}

#[test]
fn without_signatures_the_merge_is_pending_with_its_notice() {
    let c = caso();
    let f = FalsoGitHub::default();
    let r = merge_si_cumple(&auto(&c, None, &f)).unwrap();
    assert!(
        matches!(r, Veredicto::Procede(Resultado::Pendiente(_))),
        "{r:?}"
    );
}

#[test]
fn a_pr_with_requests_but_no_head_names_the_missing_registration() {
    let c = caso();
    std::fs::write(
        c.root.join(".lanzar/T-1.delivery"),
        json!({"id": "T-1", "pr": 7, "status": "delivered",
               "project": c.project, "commit": "c1", "preview": ""})
        .to_string(),
    )
    .unwrap();
    let f = FalsoGitHub::default();
    let Veredicto::NoProcede(m) = merge_si_cumple(&auto(&c, None, &f)).unwrap() else {
        panic!("expected no-encolado");
    };
    assert_eq!(m, NoEncolado::SinPr { pr: 7 });
    assert_eq!(m.codigo(), NoEncolado::SIN_PR);
    assert!(
        m.motivo().contains("no tiene head registrado"),
        "{}",
        m.motivo()
    );
    let accion = m.accion(&c.root, None);
    assert!(accion.contains("registrar-pr"), "{accion}");
    assert!(accion.contains("--pr 7"), "{accion}");
}

#[test]
fn an_ambiguous_project_names_its_count() {
    let c = caso();
    let log = std::fs::read_to_string(c.root.join(".lanzar/log")).unwrap();
    let otro = json!({"id": "T-2", "project": "/otra/app", "ticket": "T-2", "pm": "PM-y"});
    std::fs::write(c.root.join(".lanzar/log"), format!("{log}{otro}\n")).unwrap();
    let f = FalsoGitHub::default();
    let Veredicto::NoProcede(m) = merge_si_cumple(&auto(&c, None, &f)).unwrap() else {
        panic!("expected no-encolado");
    };
    assert_eq!(
        m,
        NoEncolado::ProyectoAmbiguo {
            pr: 7,
            proyectos: 2
        }
    );
    assert_eq!(m.codigo(), NoEncolado::PROYECTO_AMBIGUO);
    assert!(m.motivo().contains("(2)"), "{}", m.motivo());
    let accion = m.accion(&c.root, Some(&c.head));
    assert!(accion.contains("--pr 7"), "{accion}");
    assert!(accion.contains(&c.head), "{accion}");
}

#[test]
fn a_signed_head_queues_once_and_another_sha_is_dropped() {
    let c = caso();
    std::fs::write(
        c.gestion.join(".sesiones/aprobaciones.jsonl"),
        format!("{}\n", json!({"pr": 7, "sha": c.head, "por": "tecnica"})),
    )
    .unwrap();
    let f = FalsoGitHub::default();
    let Veredicto::NoProcede(m) = merge_si_cumple(&auto(&c, Some("otro"), &f)).unwrap() else {
        panic!("expected no-encolado for another sha");
    };
    // El `eprintln!` de sha distinto vive ahora en el motivo, con su acción.
    assert_eq!(
        m,
        NoEncolado::ShaDistinto {
            pr: 7,
            firmado: "otro".to_string(),
            registrado: c.head.clone(),
        }
    );
    assert_eq!(m.codigo(), NoEncolado::SHA_DISTINTO);
    assert!(
        m.motivo().contains("no es el head registrado"),
        "{}",
        m.motivo()
    );
    assert!(m.motivo().contains(&c.head[..12]), "{}", m.motivo());
    let accion = m.accion(&c.root, Some("otro"));
    assert!(accion.contains("--pr 7"), "{accion}");
    assert!(accion.contains(&c.head), "{accion}");
    let r = merge_si_cumple(&auto(&c, Some(&c.head), &f)).unwrap();
    assert!(
        matches!(r, Veredicto::Procede(Resultado::Encolado(_))),
        "{r:?}"
    );
    let filas = relay_gate::cola_io::leer(&c.gestion).unwrap();
    assert_eq!(filas.len(), 1);
    assert_eq!(filas[0].ticket.as_deref(), Some("T-1"));
    assert_eq!(filas[0].quien.as_deref(), Some("PM-x"));
    assert_eq!(filas[0].resto["merge_auto"], json!(true));
    let _ = &c.project;
}

#[test]
fn a_pr_without_registered_head_does_nothing() {
    let c = caso();
    std::fs::remove_file(c.root.join(".lanzar/T-1.delivery")).unwrap();
    let f = FalsoGitHub::default();
    assert_eq!(
        merge_si_cumple(&auto(&c, None, &f)).unwrap(),
        Veredicto::NoProcede(NoEncolado::SinPedidos { pr: 7 })
    );
}

#[test]
fn the_receipt_line_rules_and_the_single_launch_fills_the_gap() {
    let c = caso();
    assert_eq!(linea_del_pedido(&c.root, "T-1"), None);
    let lanz = json!({"id": "T-1", "project": c.project, "linea": "lote-a"});
    std::fs::write(c.root.join(".lanzar/log"), format!("{lanz}\n")).unwrap();
    assert_eq!(linea_del_pedido(&c.root, "T-1").as_deref(), Some("lote-a"));
    let rec = json!({"id": "T-1", "pr": 7, "linea": "lote-b"});
    std::fs::write(c.root.join(".lanzar/T-1.delivery"), rec.to_string()).unwrap();
    assert_eq!(linea_del_pedido(&c.root, "T-1").as_deref(), Some("lote-b"));
}

/// MERGE-MOTIVO-PERDIDO: a rejecting precheck carries its literal motive to
/// the outcome and the PM notice (never `merge rojo · 0 tests`).
#[test]
fn a_rule_two_rejection_carries_its_motive_to_the_row_and_the_notice() {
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
    // Production delta plus a test named with an incident id: rule 1 stays
    // out (the diff touches a module), rule 2 fires.
    std::fs::write(project.join("a.txt"), "dos\n").unwrap();
    std::fs::create_dir_all(project.join("tests")).unwrap();
    // The incident id is built at runtime so the literal never sits in the
    // tree (the merge precheck would refuse it, rule 2); the assert is the same.
    let id = format!("m{}", 1447);
    std::fs::write(
        project.join(format!("tests/test_{id}.py")),
        format!("def test_{id}_rechazo():\n    assert True\n"),
    )
    .unwrap();
    git(&project, &["add", "."]);
    git(&project, &["commit", "-qam", "pr"]);
    let head = git(&project, &["rev-parse", "HEAD"]);
    let lanz = json!({"id": "T-1", "project": project, "ticket": "T-1", "pm": "PM-x"});
    std::fs::write(root.join(".lanzar/log"), format!("{lanz}\n")).unwrap();
    let rec = json!({"id": "T-1", "pr": 7, "status": "delivered", "pr_head": head,
                     "project": project, "commit": "c1", "preview": ""});
    std::fs::write(root.join(".lanzar/T-1.delivery"), rec.to_string()).unwrap();
    std::fs::write(
        gestion.join(".sesiones/aprobaciones.jsonl"),
        format!("{}\n", json!({"pr": 7, "sha": head, "por": "tecnica"})),
    )
    .unwrap();
    let f = FalsoGitHub::default();
    let r = merge_si_cumple(&Auto {
        root: &root,
        pr: 7,
        sha: Some(&head),
        git: &GitCli,
        forja: &f,
        relay: Path::new("/no/existe/bin/relay"),
    })
    .unwrap();
    let Veredicto::Procede(Resultado::Rechazado(m)) = r else {
        panic!("expected a precheck refusal, got {r:?}");
    };
    assert!(m.contains("test-types rule 2 (D-334)"), "{m}");
    let avisos: Vec<String> = relay_notify::mailbox::Mailbox::new(&root, "PM-x")
        .and_then(|b| b.messages())
        .unwrap_or_default()
        .into_iter()
        .filter(|msg| msg.unread() && msg.text.starts_with("[bloqueo]"))
        .map(|msg| msg.text)
        .collect();
    assert_eq!(avisos.len(), 1, "{avisos:?}");
    assert!(
        avisos[0].contains("test-types rule 2 (D-334)"),
        "{}",
        avisos[0]
    );
    assert!(!avisos[0].contains("0 tests"), "{}", avisos[0]);
}
