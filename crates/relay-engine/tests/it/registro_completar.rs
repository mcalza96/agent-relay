//! Phase 2 of registrar-pr (`registro_completar::completar`); replaces the
//! Python tests of `register.completar`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_avisos::envio::Entorno;
use relay_core::testkit::github::FalsoGitHub;
use relay_engine::lanzamiento::ubicacion;
use relay_engine::registro_completar::{completar, Completar};
use relay_git::arbol::GitCli;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

struct Mundo;

impl Entorno for Mundo {
    fn destinos(&self, _: &str, _: Option<&str>, _: Option<u64>) -> Vec<String> {
        vec!["PO".to_string()]
    }
    fn asistente(&self) -> String {
        "asistente".to_string()
    }
    fn ventana_s(&self) -> f64 {
        60.0
    }
    fn epoch(&self) -> f64 {
        1000.0
    }
    fn cuando(&self) -> String {
        "2026-12-07T12:00:00-03:00".to_string()
    }
    fn despertar(&self, _: &str) {}
}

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
    head: String,
    data: Value,
}

const ID: &str = "T-1--PM-x--1";

fn caso() -> Caso {
    let d = tempfile::tempdir().unwrap();
    let project = relay_core::fs::canonical(d.path()).unwrap().join("app");
    let root = project.join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    git(&project, &["init", "-q", "-b", "main"]);
    git(&project, &["config", "user.email", "t@t"]);
    git(&project, &["config", "user.name", "t"]);
    std::fs::write(project.join(".gitignore"), "inbox/\n").unwrap();
    std::fs::write(project.join("a.txt"), "uno\n").unwrap();
    git(&project, &["add", "."]);
    git(&project, &["commit", "-qm", "base"]);
    let base = git(&project, &["rev-parse", "HEAD"]);
    std::fs::write(project.join("b.txt"), "dos\n").unwrap();
    git(&project, &["add", "."]);
    git(&project, &["commit", "-qm", "pr"]);
    let head = git(&project, &["rev-parse", "HEAD"]);
    let (dir, rama) = ubicacion(&project, ID);
    let lanz = json!({"id": ID, "project": project, "branch": rama, "base": base,
                      "directory": dir, "pm": "PM-x"});
    std::fs::write(root.join(".lanzar/log"), format!("{lanz}\n")).unwrap();
    let data = json!({"id": ID, "project": project, "branch": rama, "base": base,
                      "directory": dir, "status": "delivered", "commit": head});
    std::fs::write(
        root.join(format!(".lanzar/{ID}.delivery")),
        data.to_string(),
    )
    .unwrap();
    Caso {
        _d: d,
        root,
        head,
        data,
    }
}

fn observado(head: &str) -> Map<String, Value> {
    json!({"pr": 7, "pr_head": head, "pr_repo": "o/r", "pr_branch": format!("dev/{ID}")})
        .as_object()
        .cloned()
        .unwrap()
}

fn correr(c: &Caso, reciente: &str) -> Result<Value, String> {
    let obs = observado(&c.head);
    let f = FalsoGitHub::default();
    completar(&Completar {
        root: &c.root,
        request_id: ID,
        pr: 7,
        observado: &obs,
        data: &c.data,
        reciente_head: reciente,
        base: Some("b4se"),
        cupo: json!({"estado": "ok"}),
        cambia_matriz: false,
        excepcion: None,
        git: &GitCli,
        forja: &f,
        relay: Path::new("/no/existe/bin/relay"),
        entorno: &Mundo,
    })
}

#[test]
fn registra_el_head_y_avisa_al_po() {
    let c = caso();
    let r = correr(&c, &c.head.clone()).unwrap();
    assert_eq!(r["pr"], json!(7));
    assert_eq!(r["pr_head"], json!(c.head));
    assert_eq!(r["rojo"], json!({"base": "b4se", "head": c.head}));
    assert_eq!(r["preview_current"], json!(false));
    assert_eq!(r["cupo_despliegues"], json!({"estado": "ok"}));
    assert_eq!(r["status"], json!("delivered"));
    let po = std::fs::read_to_string(c.root.join("PO.md")).unwrap();
    assert!(po.contains("[encargo] PR #7"), "{po}");
}

#[test]
fn un_head_nuevo_durante_el_gate_no_registra() {
    let c = caso();
    let e = correr(&c, "f00").unwrap_err();
    assert!(
        e.contains("el head del PR #7 cambió durante el gate"),
        "{e}"
    );
    let rec: Value = serde_json::from_str(
        &std::fs::read_to_string(c.root.join(format!(".lanzar/{ID}.delivery"))).unwrap(),
    )
    .unwrap();
    assert!(rec.get("pr").is_none(), "nothing written: {rec}");
}

#[test]
fn un_cambio_de_estado_durante_el_gate_no_registra() {
    let mut c = caso();
    let ruta = c.root.join(format!(".lanzar/{ID}.delivery"));
    let mut rec = c.data.clone();
    rec["status"] = json!("descartado");
    std::fs::write(&ruta, rec.to_string()).unwrap();
    let e = correr(&c, &c.head.clone()).unwrap_err();
    assert!(
        e.contains("cambió de estado durante el gate (ahora descartado)"),
        "{e}"
    );
    c.data["commit"] = json!("otro");
    std::fs::write(&ruta, c.data.to_string()).unwrap();
    c.data["commit"] = json!(c.head);
    let e = correr(&c, &c.head.clone()).unwrap_err();
    assert!(
        e.contains("cambió de estado") || e.contains("cambió durante el gate"),
        "{e}"
    );
}
