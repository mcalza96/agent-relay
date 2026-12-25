//! FUENTE-UNICA-S6 characterization, post-cut: signatures and launches
//! are event-only. No writer touches `.sesiones/aprobaciones.jsonl`,
//! `.sesiones/registro.jsonl` or `.lanzar/log`; readers answer from
//! `eventos.db`, with the frozen files as fallback only when no base (or
//! no rows) exist.
//!
//! (Pre-cut, `aprobar` dual-wrote the event plus the file row, and
//! `registrar` appended the log plus rewrote the registry. The `// CUT:`
//! lines died with the cut.)
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use relay_core::testkit::github::FakeGitHub;
use relay_engine_base::firmante::{Firmante, Sistema};
use relay_engine_entrega::aprobar::{aprobar, Aprobacion};
use relay_git::arbol::FalsoGit;
use serde_json::{json, Value};

const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

struct Nadie;

impl Sistema for Nadie {
    fn var(&self, _: &str) -> Option<String> {
        None
    }
    fn yo(&self) -> i64 {
        1
    }
    fn tabla(&self) -> Option<HashMap<String, (i64, String)>> {
        None
    }
    fn inicio(&self, _: i64) -> Option<String> {
        None
    }
}

struct Caso {
    _d: tempfile::TempDir,
    root: PathBuf,
    gestion: PathBuf,
}

fn caso() -> Caso {
    let d = tempfile::tempdir().unwrap();
    let base = relay_core::fs::canonical(d.path()).unwrap();
    let project = base.join("app");
    let gestion = base.join("gestion");
    let root = gestion.join("inbox");
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(root.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir(project.join(".git")).unwrap();
    std::fs::write(
        project.join(".agent-relay/proyecto.toml"),
        format!(
            "gestion = '{}'\nmerge_autoriza = [\"po\", \"tecnica\"]\n",
            gestion.display()
        ),
    )
    .unwrap();
    std::fs::write(
        root.join(".agent-relay/proyecto.toml"),
        "[roles.po]\nbuzon = \"claude\"\n[roles.tecnica]\nbuzon = \"claude\"\n",
    )
    .unwrap();
    Caso {
        _d: d,
        root,
        gestion,
    }
}

/// A delivered receipt of PR 7 in a fresh event base, so the signature has
/// orders to cover and the event lands in the base. The receipt carries a
/// session like every launched one (`registrar` stamps it): the launch
/// record IS the receipt, so the replacement query covers it.
fn stage_delivered_receipt(root: &Path, id: &str, pr: u64) {
    stage_receipt_with(root, id, pr, json!({}));
}

fn stage_receipt_with(root: &Path, id: &str, pr: u64, extra: Value) {
    let pid = relay_core::ids::PedidoId::nuevo(id).unwrap();
    let ruta = root.join(".lanzar").join(format!("{id}.delivery"));
    let mut datos = json!({
        "id": id, "status": "delivered", "ticket": "T-1",
        "pr": pr, "pr_head": SHA, "project": "/app",
        "session": "ses-T-1",
        "_sufijo": ".delivery", "_ruta": ruta.to_string_lossy(),
    });
    for (k, v) in extra.as_object().unwrap() {
        datos[k] = v.clone();
    }
    let mut base = relay_log::conectar(&relay_log::ruta_db(root)).unwrap();
    relay_log::importar_recibo(
        &mut base,
        root,
        &pid,
        &datos,
        "2026-12-10T00:00:00Z",
        "dev-test",
        &format!("fuente-unica-s6/{id}#1"),
    )
    .unwrap();
}

fn firmar(c: &Caso) -> Result<Value, String> {
    firmar_con(c, "ok")
}

fn firmar_con(c: &Caso, nota: &str) -> Result<Value, String> {
    let s = Nadie;
    let f = Firmante {
        root: &c.root,
        adapters: &[],
        propio: "opencode",
        sistema: &s,
    };
    let forja = FakeGitHub::default();
    // APROBAR-VE-CANDADOS: scripted git answers an empty diff for the
    // lock judge (this fixture's head deletes nothing).
    let main = "b".repeat(40);
    let base = "c".repeat(40);
    let git = FalsoGit::default()
        .con("rev-parse refs/remotes/origin/main", Ok(main.as_str()))
        .con(&format!("rev-parse {SHA}^{{commit}}"), Ok(SHA))
        .con(&format!("merge-base {main} {SHA}"), Ok(base.as_str()))
        .con(&format!("diff --unified=3 {base} {SHA} --"), Ok(""));
    aprobar(&Aprobacion {
        root: &c.root,
        pr: 7,
        sha: SHA,
        nota: Some(nota),
        candados_ok: None,
        borrado_ok: None,
        ventana_away: false,
        sin_preview: false,
        buzon: "claude",
        firmante: &f,
        git: &git,
        forja: &forja,
        relay: Path::new("/no/existe/bin/relay"),
        sin_revisores: None,
    })
}

fn eventos_aprobada(root: &Path) -> Vec<Value> {
    let base = relay_log::conectar(&relay_log::ruta_db(root)).unwrap();
    let mut q = base
        .prepare("SELECT datos, actor FROM eventos WHERE tipo = 'Approved'")
        .unwrap();
    q.query_map([], |fila| {
        let datos: String = fila.get(0)?;
        let actor: String = fila.get(1)?;
        Ok(json!({"datos": serde_json::from_str::<Value>(&datos).unwrap(), "actor": actor}))
    })
    .unwrap()
    .map(|r| r.unwrap())
    .collect()
}

#[test]
fn signature_is_event_only_no_file_row() {
    let c = caso();
    stage_delivered_receipt(&c.root, "T-1--x", 7);
    let fila = firmar(&c).unwrap();
    assert_eq!(fila["pr"], json!(7));
    // CUT: the legacy file row is gone — no file is created.
    assert!(!c.gestion.join(".sesiones/aprobaciones.jsonl").exists());
    // The native event carries the same signature. No adapter verifies a
    // session in this fixture, so the signer identity stays unrecorded
    // (`None` reads as unrecorded); the note is bound.
    // EVENTO-APROBADA (c): the signature is one `Approved{supervisor}`.
    let eventos = eventos_aprobada(&c.root);
    assert_eq!(eventos.len(), 1);
    assert_eq!(eventos[0]["actor"], json!("po"));
    assert_eq!(eventos[0]["datos"]["Approved"]["head"], json!(SHA));
    assert_eq!(
        eventos[0]["datos"]["Approved"]["source"],
        json!("supervisor")
    );
    assert_eq!(eventos[0]["datos"]["Approved"]["harness"], Value::Null);
    assert_eq!(eventos[0]["datos"]["Approved"]["sesion"], Value::Null);
    assert_eq!(eventos[0]["datos"]["Approved"]["nota"], json!("ok"));
}

/// EVENTO-APROBADA: a signature that names the owner's `/merge` comment
/// the motor read for this head is the owner's approval.
#[test]
fn a_signature_naming_the_owners_merge_is_the_owners_approval() {
    let c = caso();
    let url = "https://github.com/o/r/pull/7#issuecomment-1";
    stage_receipt_with(
        &c.root,
        "T-1--x",
        7,
        json!({"merge_github_firma_pedida": {"pr": 7, "head": SHA, "nota": url}}),
    );
    firmar_con(&c, &format!("comentario /merge del dueño: {url}")).unwrap();
    let eventos = eventos_aprobada(&c.root);
    assert_eq!(eventos.len(), 1);
    assert_eq!(eventos[0]["datos"]["Approved"]["source"], json!("owner"));
}

#[test]
fn signature_readers_serve_the_recorded_event() {
    let c = caso();
    stage_delivered_receipt(&c.root, "T-1--x", 7);
    firmar(&c).unwrap();
    // No file anywhere: the readers answer the event.
    let filas = relay_request::recibos::firmas_de_pr(&c.gestion, 7);
    assert_eq!(filas.len(), 1);
    assert_eq!(filas[0].get("sha").and_then(Value::as_str), Some(SHA));
    assert!(relay_engine_base::vida_lecturas::firmado(
        &c.gestion,
        &json!(7)
    ));
}

#[test]
fn launch_writes_receipt_and_session_row_no_files() {
    use relay_engine::lanzador::registrar::registrar;
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("g/inbox");
    let gestion = d.path().join("g");
    let q = root.join(".lanzar");
    std::fs::create_dir_all(&q).unwrap();
    let project = d.path().join("app");
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    for nombre in ["FLUJO.md", "ORG.md", "README.md"] {
        std::fs::write(project.join(".agent-relay").join(nombre), "x\n").unwrap();
    }
    let claim = q.join("P1.json.claim");
    std::fs::write(&claim, "{}").unwrap();
    std::fs::write(
        q.join("P1.delivery"),
        r#"{"id":"P1","status":"encolado","ticket":"T"}"#,
    )
    .unwrap();
    let e = json!({
        "id": "P1", "ticket": "T", "pm": "PM-a", "rol": "dev",
        "directory": project.to_string_lossy(), "project": project.to_string_lossy(),
        "_path": claim.to_str().unwrap(), "branch": "dev/P1",
        "base": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
    });
    registrar(
        &root,
        &e,
        "ses_1",
        "opencode",
        None,
        "2026-12-08T10:00:00-03:00",
    )
    .unwrap();
    // CUT: neither the launch-log append nor the session-registry file
    // write happens any more.
    assert!(!q.join("log").exists());
    assert!(!gestion.join(".sesiones/registro.jsonl").exists());
    // The receipt takes the session, and the session registry answers.
    let recibo = relay_log::receipt_at(&root, "P1").unwrap();
    assert_eq!(recibo["status"], json!("lanzado"));
    assert_eq!(recibo["session"], json!("ses_1"));
    let base = relay_log::conectar(&relay_log::ruta_db(&root)).unwrap();
    let sesiones = relay_log::sesiones(&base).unwrap();
    assert_eq!(sesiones.len(), 1);
    assert_eq!(sesiones[0]["sesion"], json!("ses_1"));
    assert_eq!(sesiones[0]["harness"], json!("opencode"));
    assert_eq!(sesiones[0]["rol"], json!("dev"));
    // The launch-record readers answer the receipt row.
    let registros = relay_log::launches_at(&root);
    assert_eq!(registros.len(), 1);
    assert_eq!(
        registros[0].get("session").and_then(Value::as_str),
        Some("ses_1")
    );
    let leidos = relay_log::launches_at(&root);
    assert_eq!(leidos.len(), 1);
    assert_eq!(leidos[0].get("id").and_then(Value::as_str), Some("P1"));
}

#[test]
fn log_readers_fall_back_to_frozen_files_without_a_base() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("g/inbox");
    let q = root.join(".lanzar");
    std::fs::create_dir_all(&q).unwrap();
    std::fs::write(
        q.join("log"),
        "{\"id\":\"P1\",\"ticket\":\"T\",\"session\":\"s1\",\"project\":\"/app\"}\n",
    )
    .unwrap();
    // No event base: the frozen-file fallback answers, so file-only
    // fixtures keep working.
    assert!(!relay_log::ruta_db(&root).is_file());
    let registros = relay_log::launches_at(&root);
    assert_eq!(registros.len(), 1);
    assert_eq!(
        registros[0].get("session").and_then(Value::as_str),
        Some("s1")
    );
    let leidos = relay_log::launches_at(&root);
    assert_eq!(leidos.len(), 1);
    assert_eq!(leidos[0].get("id").and_then(Value::as_str), Some("P1"));
}
