//! Native `aprobar`: identity from the mailbox, one row per signature, the
//! single-project rule, `--sin-preview` and the `--candados-ok` stamp.
//! Replaces test_aprobaciones, test_firma_roles_unidos and the aprobar
//! cases of test_firma_con_candados_ok, test_aprobar_con_preview and
//! test_firma_identidad (session stamped on the row).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::testkit::github::FalsoGitHub;
use relay_engine::aprobar::{aprobar, sin_pr_registrada, Aprobacion};
use relay_engine::firmante::{Adapter, Firmante, Sistema};
use relay_git::arbol::GitCli;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const HEAD: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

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
    std::fs::write(
        root.join(".lanzar/log"),
        format!("{}\n", json!({"id": "T-1", "project": project})),
    )
    .unwrap();
    Caso { _d: d, root }
}

fn firmar(
    c: &Caso,
    buzon: &str,
    candados: Option<&str>,
    sin_preview: bool,
) -> Result<Value, String> {
    let s = Nadie;
    let f = Firmante {
        root: &c.root,
        adapters: &[],
        propio: "opencode",
        sistema: &s,
    };
    firmar_como(c, buzon, candados, sin_preview, &f)
}

fn firmar_como(
    c: &Caso,
    buzon: &str,
    candados: Option<&str>,
    sin_preview: bool,
    f: &Firmante,
) -> Result<Value, String> {
    let forja = FalsoGitHub::default();
    aprobar(&Aprobacion {
        root: &c.root,
        pr: 7,
        sha: SHA,
        nota: Some("ok"),
        candados_ok: candados,
        sin_preview,
        buzon,
        firmante: f,
        git: &GitCli,
        forja: &forja,
        relay: Path::new("/no/existe/bin/relay"),
    })
}

fn filas(c: &Caso) -> Vec<Value> {
    // FUENTE-UNICA-S6: the signature lives in the event store only; the
    // file row is gone. No base (a refused signature records nothing).
    relay_log::connect_if_present(&relay_log::ruta_db(&c.root))
        .and_then(|base| relay_log::firmas(&base).ok())
        .unwrap_or_default()
}

#[test]
fn a_mailbox_without_a_role_cannot_sign() {
    let c = caso();
    let e = firmar(&c, "PM-x", None, false).unwrap_err();
    assert_eq!(e, "sin identidad válida en AGENT_RELAY_BUZON (claude)");
    assert!(filas(&c).is_empty());
}

#[test]
fn one_signature_of_the_joined_mailbox_writes_one_row() {
    let c = caso();
    // FUENTE-UNICA-S6: the event is the record, so the test stages the
    // delivered order it covers (production: you sign a delivered PR).
    let rec = json!({"id": "T-1", "pr": 7, "pr_head": SHA, "status": "delivered"});
    std::fs::write(c.root.join(".lanzar/T-1.delivery"), rec.to_string()).unwrap();
    let fila = firmar(&c, "claude", None, false).unwrap();
    assert_eq!(fila["pr"], json!(7));
    assert_eq!(fila["sha"], json!(SHA));
    assert_eq!(fila["nota"], json!("ok"));
    assert!(fila["por"].is_string(), "{fila}");
    assert!(fila["fecha"].as_str().unwrap().ends_with("+00:00"));
    assert_eq!(filas(&c).len(), 1);
}

#[test]
fn the_mailbox_must_point_at_one_project() {
    let c = caso();
    let log = std::fs::read_to_string(c.root.join(".lanzar/log")).unwrap();
    let otro = json!({"id": "T-2", "project": "/otra/app"});
    std::fs::write(c.root.join(".lanzar/log"), format!("{log}{otro}\n")).unwrap();
    assert_eq!(
        firmar(&c, "claude", None, false).unwrap_err(),
        "aprobar: el buzón no apunta a un único proyecto (2)"
    );
}

#[test]
fn sin_preview_needs_requests_of_the_pr_and_never_overwrites_a_real_preview() {
    let c = caso();
    assert_eq!(
        firmar(&c, "claude", None, true).unwrap_err(),
        "PR #7: no hay pedidos para registrar --sin-preview"
    );
    let rec = json!({"id": "T-1", "pr": 7, "pr_head": HEAD, "status": "delivered",
                     "preview": "http://localhost:3000"});
    std::fs::write(c.root.join(".lanzar/T-1.delivery"), rec.to_string()).unwrap();
    // FUENTE-UNICA-S6: readers answer the table, so the staged file enters
    // through the backfill (production: `relay log` import / auto-import).
    let mut base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    relay_log::importar(&mut base, &c.root).unwrap();
    assert_eq!(
        firmar(&c, "claude", None, true).unwrap_err(),
        "el pedido T-1 ya tiene preview real; no se pisa con --sin-preview"
    );
    assert!(filas(&c).is_empty());
}

#[test]
fn candados_ok_stamps_the_motive_and_the_signed_head() {
    let c = caso();
    // FUENTE-UNICA-S6: the signature is a machine transition bound to the
    // exact head (I3), so the receipt carries the signed head.
    let rec = json!({"id": "T-1", "pr": 7, "pr_head": SHA, "status": "delivered"});
    std::fs::write(c.root.join(".lanzar/T-1.delivery"), rec.to_string()).unwrap();
    firmar(&c, "claude", Some("assert movido a test_x"), false).unwrap();
    // FUENTE-UNICA-R4: read the projected row (batch gap-fill), not the file.
    let base = relay_log::connect_if_present(&relay_log::ruta_db(&c.root));
    let pid = relay_core::ids::PedidoId::nuevo("T-1").unwrap();
    let docs = relay_log::mostrar_recibos(base.as_ref(), &c.root, &[pid]).unwrap();
    let r: Value = docs
        .get("T-1")
        .cloned()
        .flatten()
        .expect("projected receipt");
    assert_eq!(r["candados_ok"], json!("assert movido a test_x"));
    assert_eq!(r["candados_ok_head"], json!(SHA));
}

/// This process (300) runs under `claude` (100), whose session is `s1`.
struct BajoClaude;

impl Sistema for BajoClaude {
    fn var(&self, n: &str) -> Option<String> {
        (n == "CLAUDE_CODE_SESSION_ID").then(|| "s1".to_string())
    }
    fn yo(&self) -> i64 {
        300
    }
    fn tabla(&self) -> Option<HashMap<String, (i64, String)>> {
        Some(HashMap::from([
            ("300".to_string(), (100, "relay aprobar".to_string())),
            ("100".to_string(), (1, "/usr/local/bin/claude".to_string())),
        ]))
    }
    fn inicio(&self, _: i64) -> Option<String> {
        Some("Mon Dec  7 10:00:00 2026".into())
    }
}

/// Was `test_firma_identidad::AprobarFirmaTest::test_sesion_registrada_escribe_sesion_y_harness`.
#[test]
fn a_registered_session_stamps_harness_and_session_on_the_row() {
    let c = caso();
    std::fs::write(
        c.root.join(".pm-sessions.json"),
        json!({"claude": {"harness": "claude", "id": "s1"}}).to_string(),
    )
    .unwrap();
    let adapters = vec![Adapter {
        nombre: "claude".into(),
        variables_sesion: vec!["CLAUDE_CODE_SESSION_ID".into()],
        ejecutables: vec!["claude".into()],
    }];
    let s = BajoClaude;
    let f = Firmante {
        root: &c.root,
        adapters: &adapters,
        propio: "opencode",
        sistema: &s,
    };
    // FUENTE-UNICA-S6: the event is the record: stage the covered order.
    let rec = json!({"id": "T-1", "pr": 7, "pr_head": SHA, "status": "delivered"});
    std::fs::write(c.root.join(".lanzar/T-1.delivery"), rec.to_string()).unwrap();
    let fila = firmar_como(&c, "claude", None, false, &f).unwrap();
    assert_eq!(fila["harness"], json!("claude"), "{fila}");
    assert_eq!(fila["sesion"], json!("s1"), "{fila}");
    let escrita = &filas(&c)[0];
    assert_eq!(escrita["harness"], json!("claude"));
    assert_eq!(escrita["sesion"], json!("s1"));
}

/// Was `test_firma_identidad::AprobarFirmaTest::test_sin_registro_para_el_buzon_escribe_sin_sesion`.
#[test]
fn without_a_registered_session_the_row_carries_none() {
    let c = caso();
    // FUENTE-UNICA-S6: the event is the record: stage the covered order.
    let rec = json!({"id": "T-1", "pr": 7, "pr_head": SHA, "status": "delivered"});
    std::fs::write(c.root.join(".lanzar/T-1.delivery"), rec.to_string()).unwrap();
    firmar(&c, "claude", None, false).unwrap();
    let escrita = &filas(&c)[0];
    assert!(escrita.get("harness").is_none(), "{escrita}");
    assert!(escrita.get("sesion").is_none(), "{escrita}");
}

/// Was `test_aprobar_con_preview::test_sin_flag_el_aviso_de_olvido_sigue_saliendo_igual`:
/// a signature complete without UI but with no preview recorded does not
/// merge; the row carries the `registrar-preview --linea … --sin-preview`
/// order and the receipt stays without a preview.
#[test]
fn without_the_flag_the_missing_preview_notice_names_the_line_command() {
    let c = caso();
    let rec = json!({"id": "T-1", "pr": 7, "pr_head": SHA, "status": "delivered",
                     "linea": "linea-x"});
    std::fs::write(c.root.join(".lanzar/T-1.delivery"), rec.to_string()).unwrap();
    // `claude` holds only `tecnica`: its signature completes the policy
    // without UI, while UI is still assumed for lack of a preview.
    std::fs::write(
        c.root.join(".agent-relay/proyecto.toml"),
        "[roles.po]\nbuzon = \"PO\"\n[roles.tecnica]\nbuzon = \"claude\"\n",
    )
    .unwrap();
    let fila = firmar(&c, "claude", None, false).unwrap();
    let aviso = fila["aviso_preview"].as_str().unwrap_or_default();
    assert!(aviso.starts_with("[encargo]"), "{fila}");
    assert!(aviso.contains("registrar-preview"), "{aviso}");
    assert!(aviso.contains("--linea linea-x --sin-preview"), "{aviso}");
    assert_eq!(fila["merge_auto"]["estado"], "merge-pendiente", "{fila}");
    let mut buzones: Vec<String> = std::fs::read_dir(&c.root)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| {
            std::fs::read_to_string(e.path()).is_ok_and(|t| t.contains("no hay preview registrado"))
        })
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    buzones.sort();
    assert_eq!(buzones, vec!["claude.md".to_string()]);
    // FUENTE-UNICA-S2 item 4b: the strict batch reads the table only
    // and this path never projected the receipt; read through the root
    // reader (row first, live file for the gap).
    let r: Value = relay_log::receipt_at(&c.root, "T-1").expect("receipt");
    assert!(r.get("preview").is_none(), "{r}");
}

/// APROBAR-DICE-POR-QUE: firmar una PR sin pedidos no calla ni falla: la
/// fila trae `merge_auto.no-encolado` con motivo y acción exacta, y los
/// datos de la firma (por, fecha) quedan en la fila aunque nada se encole.
#[test]
fn without_requests_the_signed_row_says_why_nothing_queued() {
    let c = caso();
    // Sin delivery: el pedido existe en el registro pero sin PR registrada.
    let fila = firmar(&c, "claude", None, false).unwrap();
    assert!(fila["por"].is_string(), "{fila}");
    assert!(fila["fecha"].is_string(), "{fila}");
    assert_eq!(fila["merge_auto"]["estado"], "no-encolado", "{fila}");
    assert_eq!(fila["merge_auto"]["codigo"], "pr-sin-pedidos", "{fila}");
    assert!(
        fila["merge_auto"]["motivo"]
            .as_str()
            .unwrap_or_default()
            .contains("no tiene pedidos"),
        "{fila}"
    );
    let accion = fila["merge_auto"]["accion"].as_str().unwrap_or_default();
    assert!(accion.contains("registrar-pr"), "{accion}");
    assert!(accion.contains("--pedido <id>"), "{accion}");
    assert!(accion.contains("--pr 7"), "{accion}");
    assert!(accion.contains(SHA), "{accion}");
    // Sin pedidos no hay evento que guardar: la firma vive en la fila y el
    // CLI sale distinto de cero con `sin_pr_registrada`.
    assert!(filas(&c).is_empty());
    assert!(sin_pr_registrada(&fila));
}

/// Was `test_merge_auto_robusto::AvisoSinPreviewTest::test_con_preview_sin_po_sigue_sin_aviso_de_preview`:
/// with a real preview recorded the missing-preview notice never goes out.
#[test]
fn a_real_preview_leaves_no_missing_preview_notice() {
    let c = caso();
    let rec = json!({"id": "T-1", "pr": 7, "pr_head": SHA, "status": "delivered",
                     "linea": "linea-x", "preview": {"url": "http://localhost:3000"}});
    std::fs::write(c.root.join(".lanzar/T-1.delivery"), rec.to_string()).unwrap();
    std::fs::write(
        c.root.join(".agent-relay/proyecto.toml"),
        "[roles.po]\nbuzon = \"PO\"\n[roles.tecnica]\nbuzon = \"claude\"\n",
    )
    .unwrap();
    let fila = firmar(&c, "claude", None, false).unwrap();
    assert!(fila.get("aviso_preview").is_none(), "{fila}");
    assert_ne!(fila["merge_auto"]["estado"], "merge-encolado", "{fila}");
}
