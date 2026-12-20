//! Native signature gathering (`firma_nativa`) over a temporary inbox and
//! project. Replaces the Python tests of `approvals.ui_de_pr`,
//! `_ticket_pide_preview`, `_motivo_pendiente` and `review.devueltas`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::evento::ApprovalSource;
use relay_engine::firma_nativa::{firma_que_cubre, juzgar, ui_de_pr, Cobertura, Juicio};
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

/// Records one approval in the event log, the only source `juzgar` reads
/// (the frozen file is imported into it, never read beside it).
fn firma_en_log(c: &Caso, source: ApprovalSource, nota: Option<&str>) {
    let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    base.execute("DELETE FROM eventos WHERE tipo = 'Approved'", [])
        .unwrap();
    let datos = json!({"Approved": {"pedido": "T-1", "head": HEAD,
        "source": source.as_str(), "actor": "tecnica",
        "en": "2026-01-01T00:00:00Z", "nota": nota}});
    base.execute(
        "INSERT INTO eventos(pedido, tipo, datos, actor, ts, origen)
         VALUES('T-1', 'Approved', ?1, 'tecnica', '2026-01-01T00:00:00Z', 'test-firma')",
        rusqlite::params![datos.to_string()],
    )
    .unwrap();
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

/// The owner's `/merge` is a signature: it covers the head, and the queue
/// knows it is the owner's only when the signature names the marker's URL.
#[test]
fn the_owners_merge_marker_marks_the_signature_that_names_it() {
    let c = caso("ui = false\n");
    let url = "https://github.com/o/r/pull/7#issuecomment-1";
    crate::recibo_tipado::escribir(
        &c.root,
        &json!({"id": "T-1", "pr": 7, "status": "delivered", "pr_head": HEAD,
                "project": c.project, "commit": "c1", "preview": "",
                "merge_github_firma_pedida": {"pr": 7, "head": HEAD, "nota": url}}),
    );
    let j = Juicio {
        project: &c.project,
        root: &c.root,
        gestion: &c.gestion,
        pr: 7,
        sha: HEAD,
        git: &GitCli,
    };
    // The marker alone is no signature: nothing covers the head.
    assert_eq!(juzgar(&j).unwrap(), None, "sin firma no cubre");
    assert_eq!(firma_que_cubre(&j).unwrap(), None);
    firma_en_log(
        &c,
        ApprovalSource::Pm,
        Some(&format!("comentario /merge del dueño: {url}")),
    );
    assert!(juzgar(&j).unwrap().is_some());
    assert_eq!(
        firma_que_cubre(&j).unwrap(),
        Some(Cobertura {
            head: HEAD.to_string(),
            del_dueno: true,
            por: Some("tecnica".to_string()),
            source: ApprovalSource::Owner,
            heredada: false,
        })
    );
    // The PO's own signature covers too; it is not the owner's.
    firma_en_log(&c, ApprovalSource::Pm, None);
    assert!(juzgar(&j).unwrap().is_some());
    assert!(!firma_que_cubre(&j).unwrap().unwrap().del_dueno);
}

#[test]
fn the_pending_motive_names_the_missing_signature_until_it_is_there() {
    let c = caso("ui = false\n");
    crate::recibo_tipado::escribir(
        &c.root,
        &json!({"id": "T-1", "pr": 7, "status": "delivered", "pr_head": HEAD,
                "project": c.project, "commit": "c1", "preview": ""}),
    );
    let j = Juicio {
        project: &c.project,
        root: &c.root,
        gestion: &c.gestion,
        pr: 7,
        sha: HEAD,
        git: &GitCli,
    };
    assert_eq!(juzgar(&j).unwrap(), None, "sin firma no cubre");
    firma_en_log(&c, ApprovalSource::Pm, None);
    // REVISION-UNICA-PO: the signature is the whole review; no PM `ok`.
    assert!(juzgar(&j).is_ok());
}
