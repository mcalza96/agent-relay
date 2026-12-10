//! Queueing a merge natively (`merge_encolar`). Replaces the Python tests of
//! `encolar_merge`, `candados_ok_vigente` and `focus.clase_ticket`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::testkit::github::FalsoGitHub;
use relay_engine::merge_encolar::{
    candados_ok_vigente, clase_ticket, encolar_merge, Encargo, Salida,
};
use relay_engine::merge_previo::Previo;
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

fn firmantes() -> Vec<String> {
    vec!["PO".into(), "claude".into()]
}

#[test]
fn only_a_validated_bug_header_is_a_bug() {
    let f = firmantes();
    let valido = "# T\n\n**clase:** bug\n**clase-validada:** claude\n\ncuerpo";
    assert_eq!(clase_ticket(Some(valido), &f), "bug");
    let sin_validar = "# T\n\nclase: bug\n\ncuerpo";
    assert_eq!(clase_ticket(Some(sin_validar), &f), "mejora");
    let ajeno = "# T\n\nclase: bug\nclase-validada: PM-x\n";
    assert_eq!(clase_ticket(Some(ajeno), &f), "mejora");
    let repetida = "# T\n\nclase: bug\nclase: bug\nclase-validada: claude\n";
    assert_eq!(clase_ticket(Some(repetida), &f), "mejora");
    let tras_titulo = "# T\n\n## Contexto\nclase: bug\nclase-validada: claude\n";
    assert_eq!(clase_ticket(Some(tras_titulo), &f), "mejora");
    assert_eq!(clase_ticket(None, &f), "mejora");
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
    Caso {
        _d: d,
        gestion,
        root,
        project,
        head,
    }
}

fn recibo(c: &Caso, extra: serde_json::Value) {
    let mut d = json!({"id": "T-1", "pr": 7, "status": "delivered", "pr_head": c.head,
                       "project": c.project, "commit": "c1", "pm": "PM-x", "preview": ""});
    for (k, v) in extra.as_object().unwrap() {
        d[k] = v.clone();
    }
    std::fs::write(c.root.join(".lanzar/T-1.delivery"), d.to_string()).unwrap();
}

#[test]
fn the_registered_lock_authorization_holds_only_over_its_head() {
    let c = caso();
    recibo(
        &c,
        json!({"candados_ok": "reemplazo real", "candados_ok_head": c.head}),
    );
    let vigente = candados_ok_vigente(&c.root, 7, None, Some(&c.head)).unwrap();
    assert_eq!(vigente.as_deref(), Some("reemplazo real"));
    assert_eq!(
        candados_ok_vigente(&c.root, 7, None, Some("otro")).unwrap(),
        None
    );
    let explicita = candados_ok_vigente(&c.root, 7, Some("ya"), Some("otro")).unwrap();
    assert_eq!(explicita.as_deref(), Some("ya"));
}

fn encargo<'a>(c: &'a Caso, f: &'a FalsoGitHub) -> Encargo<'a> {
    Encargo {
        previo: Previo {
            project: &c.project,
            root: &c.root,
            gestion: &c.gestion,
            pr: 7,
            head: Some(&c.head),
            candados_ok: None,
            merge_auto: false,
            linea: None,
            git: &GitCli,
            forja: f,
        },
        ticket: Some("T-1"),
        pm: Some("PM-x"),
        request_id: Some("T-1"),
        sin_rojo: None,
        relay: Path::new("/no/existe/bin/relay"),
    }
}

#[test]
fn an_unsigned_merge_is_refused_and_queues_nothing() {
    let c = caso();
    recibo(&c, json!({}));
    let f = FalsoGitHub::default();
    let s = encolar_merge(&encargo(&c, &f)).unwrap();
    assert!(matches!(s, Salida::Rechazado(_)), "{s:?}");
    assert!(relay_gate::cola_io::leer(&c.gestion).unwrap().is_empty());
}

#[test]
fn a_signed_merge_queues_one_merge_row_with_its_origin() {
    let c = caso();
    recibo(&c, json!({}));
    std::fs::write(
        c.gestion.join(".sesiones/aprobaciones.jsonl"),
        format!("{}\n", json!({"pr": 7, "sha": c.head, "por": "tecnica"})),
    )
    .unwrap();
    let f = FalsoGitHub::default();
    let s = encolar_merge(&encargo(&c, &f)).unwrap();
    let Salida::Encolado(id) = s else {
        panic!("{s:?}")
    };
    let filas = relay_gate::cola_io::leer(&c.gestion).unwrap();
    let fila = filas.iter().find(|f| f.id == id).unwrap();
    assert_eq!(fila.tipo, "merge");
    assert_eq!(fila.pr, Some(7));
    assert_eq!(fila.clase.as_deref(), Some("mejora"));
    assert_eq!(fila.resto["origen"], json!({"request_id": "T-1", "pr": 7}));
}
