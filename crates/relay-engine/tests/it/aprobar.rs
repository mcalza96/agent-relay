//! Native `aprobar`: identity from the mailbox, one row per signature, the
//! single-project rule, `--sin-preview` and the `--candados-ok` stamp.
//! Replaces test_aprobaciones, test_firma_roles_unidos and the aprobar
//! cases of test_firma_con_candados_ok, test_aprobar_con_preview and
//! test_firma_identidad (session stamped on the row).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::testkit::github::FakeGitHub;
use relay_engine_base::firmante::{Adapter, Firmante, Sistema};
use relay_engine_entrega::aprobar::{aprobar, sin_pr_registrada, Aprobacion};
use relay_git::arbol::FalsoGit;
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
    caso_con(false)
}

fn caso_con_borrados() -> Caso {
    caso_con(true)
}

fn caso_con(borrados_al_dueno: bool) -> Caso {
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
            "gestion = '{}'\nmerge_autoriza = [\"po\", \"tecnica\"]\n{}",
            gestion.display(),
            if borrados_al_dueno {
                "[firma]\nzonas = [\"src/**\"]\nborrados_al_dueno = true\n"
            } else {
                ""
            }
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
    firmar_como(c, buzon, candados, sin_preview, None, &firmante(c))
}

fn firmante(c: &Caso) -> Firmante<'_> {
    const NADIE: Nadie = Nadie;
    Firmante {
        root: &c.root,
        adapters: &[],
        propio: "opencode",
        sistema: &NADIE,
    }
}

fn firmar_como(
    c: &Caso,
    buzon: &str,
    candados: Option<&str>,
    sin_preview: bool,
    sin_revisores: Option<&str>,
    f: &Firmante,
) -> Result<Value, String> {
    let forja = FakeGitHub::default();
    // APROBAR-VE-CANDADOS: the lock judge reads git before signing; the
    // scripted double answers an empty diff (the fake head deletes
    // nothing), like the empty `.git` of this fixture did before.
    let base = "c".repeat(40);
    let git = FalsoGit::default()
        .con("rev-parse refs/remotes/origin/main", Ok(HEAD))
        .con(&format!("rev-parse {SHA}^{{commit}}"), Ok(SHA))
        .con(&format!("merge-base {HEAD} {SHA}"), Ok(base.as_str()))
        .con(&format!("diff --unified=3 {base} {SHA} --"), Ok(""));
    aprobar(&Aprobacion {
        root: &c.root,
        pr: 7,
        sha: SHA,
        nota: Some("ok"),
        candados_ok: candados,
        borrado_ok: None,
        ventana_away: false,
        sin_preview,
        sin_revisores,
        buzon,
        firmante: f,
        git: &git,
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

const DIFF_FUNCION: &str = "diff --git a/src/a.rs b/src/a.rs\n\
--- a/src/a.rs\n\
+++ b/src/a.rs\n\
@@ -1,2 +1,1 @@\n\
-fn viejo() {}\n\
 fn queda() {}\n";

const DIFF_ASSERT: &str = "diff --git a/tests/test_x.py b/tests/test_x.py\n\
--- a/tests/test_x.py\n\
+++ b/tests/test_x.py\n\
@@ -1,2 +1,1 @@\n\
-    assert uno\n\
     assert dos\n";

fn firmar_con_diff(
    c: &Caso,
    diff: &str,
    borrado_ok: Option<&str>,
    ventana_away: bool,
) -> Result<Value, String> {
    let f = firmante(c);
    let forja = FakeGitHub::default();
    let base = "c".repeat(40);
    let git = FalsoGit::default()
        .con("rev-parse refs/remotes/origin/main", Ok(HEAD))
        .con(&format!("rev-parse {SHA}^{{commit}}"), Ok(SHA))
        .con(&format!("merge-base {HEAD} {SHA}"), Ok(base.as_str()))
        .con(&format!("diff --unified=3 {base} {SHA} --"), Ok(diff));
    aprobar(&Aprobacion {
        root: &c.root,
        pr: 7,
        sha: SHA,
        nota: Some("ok"),
        candados_ok: None,
        borrado_ok,
        ventana_away,
        sin_preview: false,
        sin_revisores: None,
        buzon: "claude",
        firmante: &f,
        git: &git,
        forja: &forja,
        relay: Path::new("/no/existe/bin/relay"),
    })
}

fn sembrar_pedido(c: &Caso) {
    let rec = json!({"id": "T-1", "pr": 7, "pr_head": SHA, "status": "delivered"});
    std::fs::write(c.root.join(".lanzar/T-1.delivery"), rec.to_string()).unwrap();
}

fn recibo_proyectado(c: &Caso) -> Value {
    let base = relay_log::connect_if_present(&relay_log::ruta_db(&c.root));
    let pid = relay_core::ids::PedidoId::nuevo("T-1").unwrap();
    let docs = relay_log::mostrar_recibos(base.as_ref(), &c.root, &[pid]).unwrap();
    docs.get("T-1")
        .cloned()
        .flatten()
        .expect("projected receipt")
}

// BORRAR-FUNCIONES-AL-DUENO (punto 5): con la clave, sin texto ni ventana
// se rechaza antes de escribir nada, nombrando la función y su archivo.
#[test]
fn aprobar_rechaza_funciones_borradas_sin_borrado_ok_y_no_escribe_firma() {
    let c = caso_con_borrados();
    sembrar_pedido(&c);
    let e = firmar_con_diff(&c, DIFF_FUNCION, None, false).unwrap_err();
    assert!(e.contains("viejo"), "{e}");
    assert!(e.contains("src/a.rs"), "{e}");
    assert!(e.contains("--borrado-ok \"<palabras del dueño>\""), "{e}");
    assert!(e.contains("relay dev_worktree aprobar"), "{e}");
    assert!(filas(&c).is_empty(), "sin firma escrita");
}

#[test]
fn aprobar_firma_con_borrado_ok_y_guarda_el_texto_y_la_lista() {
    let c = caso_con_borrados();
    sembrar_pedido(&c);
    let fila = firmar_con_diff(&c, DIFF_FUNCION, Some("el dueño lo vio M-1"), false).unwrap();
    assert_eq!(fila["borrado_ok"], json!("el dueño lo vio M-1"), "{fila}");
    assert_eq!(
        fila["funciones_borradas"],
        json!([{"ruta": "src/a.rs", "nombre": "viejo"}]),
        "{fila}"
    );
    let r = recibo_proyectado(&c);
    assert_eq!(r["borrado_ok"], json!("el dueño lo vio M-1"), "{r}");
    assert_eq!(r["borrado_ok_head"], json!(SHA), "{r}");
    assert_eq!(
        r["borrado_ok_funciones"],
        json!([{"ruta": "src/a.rs", "nombre": "viejo"}]),
        "{r}"
    );
}

#[test]
fn aprobar_con_ventana_away_firma_y_guarda_la_lista_con_ese_motivo() {
    let c = caso_con_borrados();
    sembrar_pedido(&c);
    firmar_con_diff(&c, DIFF_FUNCION, None, true).unwrap();
    let r = recibo_proyectado(&c);
    assert_eq!(r["borrado_ok"], json!("ventana away"), "{r}");
    assert_eq!(
        r["borrado_ok_funciones"],
        json!([{"ruta": "src/a.rs", "nombre": "viejo"}]),
        "{r}"
    );
}

#[test]
fn aprobar_sin_los_dos_sellos_nombra_ambos() {
    let c = caso_con_borrados();
    sembrar_pedido(&c);
    let diff = format!("{DIFF_FUNCION}{DIFF_ASSERT}");
    let e = firmar_con_diff(&c, &diff, None, false).unwrap_err();
    assert!(e.contains("--candados-ok"), "{e}");
    assert!(e.contains("--borrado-ok"), "{e}");
    assert!(e.contains("viejo"), "{e}");
    assert!(filas(&c).is_empty(), "sin firma escrita");
}

#[test]
fn aprobar_con_borrado_ok_vacio_es_error() {
    let c = caso_con_borrados();
    sembrar_pedido(&c);
    let e = firmar_con_diff(&c, DIFF_FUNCION, Some("  "), false).unwrap_err();
    assert!(e.contains("--borrado-ok"), "{e}");
    assert!(filas(&c).is_empty(), "sin firma escrita");
}

// Punto 3: sin la clave, el mismo head firma como hoy.
#[test]
fn aprobar_sin_la_clave_ignora_las_funciones_borradas() {
    let c = caso();
    sembrar_pedido(&c);
    firmar_con_diff(&c, DIFF_FUNCION, None, false).unwrap();
    assert_eq!(filas(&c).len(), 1);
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

/// A checkout reached through a symlink is one project, not two: a machine
/// that moved its repo records both spellings in the same log.
#[cfg(unix)]
#[test]
fn two_spellings_of_one_directory_are_one_project() {
    let c = caso();
    let log = std::fs::read_to_string(c.root.join(".lanzar/log")).unwrap();
    let primero: Value = serde_json::from_str(log.lines().next().unwrap()).unwrap();
    let enlace = c._d.path().join("enlace");
    let real = std::path::Path::new(primero["project"].as_str().unwrap());
    relay_core::fs::enlazar_dir(real, &enlace).unwrap();
    let otro = json!({"id": "T-2", "project": enlace});
    std::fs::write(c.root.join(".lanzar/log"), format!("{log}{otro}\n")).unwrap();
    let rec = json!({"id": "T-1", "pr": 7, "pr_head": SHA, "status": "delivered"});
    std::fs::write(c.root.join(".lanzar/T-1.delivery"), rec.to_string()).unwrap();
    firmar(&c, "claude", None, false).unwrap();
    assert_eq!(filas(&c).len(), 1);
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
pub struct BajoClaude;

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
    let fila = firmar_como(&c, "claude", None, false, None, &f).unwrap();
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
    assert_ne!(fila["merge_auto"]["estado"], "merge-encolado", "{fila}");
}

/// The app checkout of the case.
fn proyecto(c: &Caso) -> PathBuf {
    c.root.parent().unwrap().parent().unwrap().join("app")
}

/// The project declares two lenses, so a head waits for both.
fn con_revisores(c: &Caso) {
    let project = proyecto(c);
    std::fs::write(
        project.join(".agent-relay/proyecto.toml"),
        format!(
            "gestion = '{}'\nmerge_autoriza = [\"po\", \"tecnica\"]\n\
             [revisores]\nn = 2\nlentes = [\"inverso\", \"comportamiento\"]\n",
            c.root.parent().unwrap().display()
        ),
    )
    .unwrap();
}

fn pr_abierta() -> relay_core::evento::Evento {
    use relay_core::evento::{Actor, Evento, Instante};
    use relay_core::ids::{NumeroPr, PedidoId, Sha};
    Evento::PrAbierta {
        pedido: PedidoId::nuevo("T-1").unwrap(),
        pr: NumeroPr::nuevo(7).unwrap(),
        head: Sha::nuevo(SHA).unwrap(),
        actor: Actor::nuevo("test").unwrap(),
        en: Instante::nuevo(relay_core::tiempo::ahora_iso()).unwrap(),
    }
}

fn revisado(lente: &str) -> relay_core::evento::Evento {
    use relay_core::evento::{Actor, Confidence, Evento, Instante};
    use relay_core::ids::{PedidoId, Sha};
    Evento::Revisado {
        pedido: PedidoId::nuevo("T-1").unwrap(),
        head: Sha::nuevo(SHA).unwrap(),
        lente: lente.to_string(),
        veredicto: "ok".to_string(),
        n_hallazgos: 0,
        actor: Actor::nuevo("revisor").unwrap(),
        en: Instante::nuevo(relay_core::tiempo::ahora_iso()).unwrap(),
        confidence: Some(Confidence::Low),
        n_blocking: 0,
    }
}

/// Stages the delivered order and records the head's round with `lentes`.
fn sembrar_ronda(c: &Caso, lentes: &[&str]) {
    let project = proyecto(c);
    let rec = json!({"id": "T-1", "pr": 7, "pr_head": SHA, "commit": SHA, "ticket": "T-1",
                     "project": project.to_string_lossy(), "status": "delivered",
                     "base": SHA, "pr_repo": "o/r"});
    std::fs::write(c.root.join(".lanzar/T-1.delivery"), rec.to_string()).unwrap();
    let mut base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    relay_log::importar(&mut base, &c.root).unwrap();
    let mut eventos = vec![pr_abierta()];
    eventos.extend(lentes.iter().map(|l| revisado(l)));
    for e in eventos {
        relay_log::registrar(&mut base, &e, relay_log::Origen::numerado("test"), None).unwrap();
    }
}

fn anotar_revision(c: &Caso, lente: &str) {
    let mut base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
    relay_log::registrar(
        &mut base,
        &revisado(lente),
        relay_log::Origen::numerado("test"),
        None,
    )
    .unwrap();
}

/// REVISION-ANTES-DE-FIRMA (criterio 1): one of two lenses with a verdict
/// refuses the signature naming the missing one; the second verdict passes.
#[test]
fn la_firma_espera_la_ronda_de_lentes() {
    let c = caso();
    con_revisores(&c);
    sembrar_ronda(&c, &["inverso"]);
    let e = firmar(&c, "claude", None, false).unwrap_err();
    assert!(e.contains("comportamiento"), "{e}");
    assert!(e.contains("quedan"), "{e}");
    assert!(e.contains("--sin-revisores"), "{e}");
    anotar_revision(&c, "comportamiento");
    firmar(&c, "claude", None, false).unwrap();
}

/// Once `[revisores] espera_max_min` runs out the missing lens no longer
/// refuses the signature: the request already went out without it.
#[test]
fn la_firma_pasa_cuando_vence_la_espera_de_revisores() {
    let c = caso();
    con_revisores(&c);
    let project = proyecto(&c);
    let cfg = format!(
        "{}\nespera_max_min = 0\n",
        std::fs::read_to_string(project.join(".agent-relay/proyecto.toml")).unwrap()
    );
    std::fs::write(project.join(".agent-relay/proyecto.toml"), cfg).unwrap();
    sembrar_ronda(&c, &["inverso"]);
    firmar(&c, "claude", None, false).unwrap();
}

/// `--sin-revisores "<motivo>"` signs before the round ends and the
/// `Approved` event keeps the motive.
#[test]
fn sin_revisores_firma_y_el_evento_guarda_el_motivo() {
    let c = caso();
    con_revisores(&c);
    sembrar_ronda(&c, &["inverso"]);
    let motivo = "el diff es trivial y la ronda no aporta";
    firmar_como(&c, "claude", None, false, Some(motivo), &firmante(&c)).unwrap();
    let base = relay_log::connect_if_present(&relay_log::ruta_db(&c.root)).unwrap();
    let guardado: String = base
        .query_row(
            "SELECT json_extract(datos, '$.Approved.sin_revisores') FROM eventos \
             WHERE tipo = 'Approved' AND pedido = 'T-1'",
            [],
            |f| f.get(0),
        )
        .unwrap();
    assert_eq!(guardado, motivo);
}
