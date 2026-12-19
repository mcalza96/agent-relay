//! Native signature gathering (`firma_nativa`) over a temporary inbox and
//! project. Replaces the Python tests of `approvals.ui_de_pr`,
//! `_ticket_pide_preview`, `_sesion_de_buzon`, `_motivo_pendiente` and
//! `review.devueltas`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_engine::firma_nativa::{
    firma_que_cubre, frenos, juzgar, sesion_de_buzon, ui_de_pr, Cobertura, Juicio,
};
use relay_git::arbol::GitCli;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const HEAD: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

struct Caso {
    _d: tempfile::TempDir,
    gestion: PathBuf,
    root: PathBuf,
    project: PathBuf,
}

fn caso(toml: &str) -> Caso {
    let d = tempfile::tempdir().unwrap();
    let gestion = d.path().join("gestion");
    let root = gestion.join("inbox");
    let project = d.path().join("app");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(gestion.join(".sesiones")).unwrap();
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    std::fs::write(project.join(".agent-relay/proyecto.toml"), toml).unwrap();
    Caso {
        _d: d,
        gestion,
        root,
        project,
    }
}

fn recibo(c: &Caso, id: &str, extra: Value) {
    let mut d = json!({"id": id, "pr": 7, "status": "delivered", "pr_head": HEAD,
                       "project": c.project, "commit": "c1"});
    for (k, v) in extra.as_object().unwrap() {
        d[k] = v.clone();
    }
    std::fs::write(c.root.join(format!(".lanzar/{id}.delivery")), d.to_string()).unwrap();
}

fn ticket(gestion: &Path, id: &str, cabecera: &str) {
    let dir = gestion.join("epic-x/tickets");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join(format!("{id}.md")),
        format!("# {id}\n\n{cabecera}\n"),
    )
    .unwrap();
}

#[test]
fn ui_false_only_asks_preview_when_the_ticket_says_so() {
    let c = caso("ui = false\n");
    recibo(&c, "T-1", json!({}));
    assert_eq!(ui_de_pr(&c.root, 7, &GitCli).unwrap(), Some(false));
    ticket(&c.gestion, "T-1", "**preview:** si");
    assert_eq!(ui_de_pr(&c.root, 7, &GitCli).unwrap(), Some(true));
    assert_eq!(ui_de_pr(&c.root, 8, &GitCli).unwrap(), None);
}

#[test]
fn undeclared_ui_follows_the_receipt_preview() {
    let c = caso("");
    recibo(&c, "T-1", json!({"preview": ""}));
    assert_eq!(ui_de_pr(&c.root, 7, &GitCli).unwrap(), Some(false));
    recibo(&c, "T-1", json!({}));
    assert_eq!(ui_de_pr(&c.root, 7, &GitCli).unwrap(), Some(true));
}

#[test]
fn a_live_return_brakes_and_an_old_one_does_not() {
    let c = caso("");
    recibo(
        &c,
        "T-1",
        json!({"revision": {"veredicto": "devuelve", "commit": "c1", "motivo": "falta test"}}),
    );
    assert_eq!(
        frenos(&c.root, 7).unwrap(),
        vec!["el PM devolvió el pedido T-1: falta test"]
    );
    recibo(
        &c,
        "T-1",
        json!({"revision": {"veredicto": "devuelve", "commit": "c0", "motivo": "viejo"}}),
    );
    assert!(frenos(&c.root, 7).unwrap().is_empty());
}

/// The owner's `/merge` is a signature: it covers the head, and the queue
/// knows it is the owner's only when the signature names the marker's URL.
#[test]
fn the_owners_merge_marker_marks_the_signature_that_names_it() {
    let c = caso("ui = false\n");
    let url = "https://github.com/o/r/pull/7#issuecomment-1";
    recibo(
        &c,
        "T-1",
        json!({"preview": "",
               "merge_github_firma_pedida": {"pr": 7, "head": HEAD, "nota": url}}),
    );
    let firmas = |nota: Option<String>| {
        let mut f = json!({"pr": 7, "sha": HEAD, "por": "tecnica"});
        if let Some(n) = nota {
            f["nota"] = json!(n);
        }
        std::fs::write(
            c.gestion.join(".sesiones/aprobaciones.jsonl"),
            format!("{f}\n"),
        )
        .unwrap();
    };
    let j = Juicio {
        project: &c.project,
        root: &c.root,
        gestion: &c.gestion,
        pr: 7,
        sha: HEAD,
        ui: None,
        git: &GitCli,
    };
    // The marker alone is no signature: nothing covers the head.
    let falta = juzgar(&j).expect_err("sin firma no cumple");
    assert!(falta.contains("faltan aprobaciones tecnica"), "{falta}");
    assert_eq!(firma_que_cubre(&j).unwrap(), None);
    firmas(Some(format!("comentario /merge del dueño: {url}")));
    assert!(juzgar(&j).is_ok());
    assert_eq!(
        firma_que_cubre(&j).unwrap(),
        Some(Cobertura {
            head: HEAD.to_string(),
            del_dueno: true,
            por: Some("tecnica".to_string()),
        })
    );
    // The PO's own signature covers too; it is not the owner's.
    firmas(None);
    assert!(juzgar(&j).is_ok());
    assert!(!firma_que_cubre(&j).unwrap().unwrap().del_dueno);
}

#[test]
fn the_session_registry_skips_one_being_created() {
    let c = caso("");
    std::fs::write(
        c.root.join(".pm-sessions.json"),
        json!({"PO": {"harness": "claude", "id": "s1"}, "PM-x": {"harness": "opencode", "id": "s2", "creating": true}}).to_string(),
    )
    .unwrap();
    assert_eq!(
        sesion_de_buzon(&c.root, "PO"),
        Some(("claude".into(), "s1".into()))
    );
    assert_eq!(sesion_de_buzon(&c.root, "PM-x"), None);
}

#[test]
fn the_pending_motive_names_the_missing_signature_until_it_is_there() {
    let c = caso("ui = false\n");
    recibo(&c, "T-1", json!({"preview": ""}));
    let j = Juicio {
        project: &c.project,
        root: &c.root,
        gestion: &c.gestion,
        pr: 7,
        sha: HEAD,
        ui: None,
        git: &GitCli,
    };
    let falta = juzgar(&j).expect_err("sin firma no cumple");
    assert!(
        falta.contains("tecnica") || falta.contains("firma"),
        "{falta}"
    );
    std::fs::write(
        c.gestion.join(".sesiones/aprobaciones.jsonl"),
        format!(
            "{}\n",
            json!({"pr": 7, "sha": HEAD, "por": "tecnica", "rol": "tecnica"})
        ),
    )
    .unwrap();
    // REVISION-UNICA-PO: the signature is the whole review; no PM `ok`.
    assert!(juzgar(&j).is_ok());
}
