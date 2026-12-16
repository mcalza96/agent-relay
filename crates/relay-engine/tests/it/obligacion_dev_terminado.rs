//! OBLIGACION-DEV-TERMINADO: an obligation asked by a dev whose run already
//! ended closes instead of reminding and escalating forever; anything else
//! reminds like before.
//!
//! Terminated is the engine predicate (`dev_terminado`, the same one that
//! refuses a send): no live attempt behind the mailbox. A newer live attempt
//! of the same ticket keeps the obligation open even when an older attempt
//! already ended with a terminal receipt (R1 closed on any terminal receipt
//! of the ticket, live or not).
#![allow(clippy::expect_used)]

use relay_avisos::compromiso::PLAZO_SECS;
use relay_avisos::drenar::{pasar, Ejecutor};
use relay_core::epoch_of;
use relay_engine::destinatario_envio::dev_terminado;

const ABIERTA: &str = "2026-12-08 15:04 +0000";

struct Roles;

impl Ejecutor for Roles {
    fn buzon_de_rol(&self, rol: &str) -> Option<String> {
        matches!(rol, "tecnica" | "po").then(|| "claude".to_string())
    }
    fn publicar_estado(&self, _: &str, _: &str, _: bool) -> Result<(), String> {
        Ok(())
    }
    fn libre_gb(&self, _: &std::path::Path) -> f64 {
        f64::INFINITY
    }
    fn despertar(&self, _: &str) {}
}

/// Temp opencode store with `ses-viva` and `ses-viva-2` busy, shared by every
/// test in this file. One path for all (concurrent `set_var` of the same
/// value is benign); titles avoid `dev ` so no live-process check orphans
/// them. Tests without launch records never read it.
fn fondo_ocupado() -> &'static std::path::Path {
    static FONDO: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    let tmp = FONDO.get_or_init(|| {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db = tmp.path().join("opencode.db");
        let base = rusqlite::Connection::open(&db).expect("opencode db");
        base.execute_batch(
            "CREATE TABLE session_v2 (id TEXT PRIMARY KEY, time_archived INTEGER, \
             time_busy INTEGER, time_idle INTEGER, title TEXT)",
        )
        .expect("schema");
        for sesion in ["ses-viva", "ses-viva-2"] {
            base.execute(
                "INSERT INTO session_v2 (id, time_archived, time_busy, time_idle, title) \
                 VALUES (?1, NULL, 200, 100, 'PM-x')",
                [sesion],
            )
            .expect("row");
        }
        std::env::set_var("OPENCODE_DB", &db);
        tmp
    });
    std::env::set_var("OPENCODE_DB", tmp.path().join("opencode.db"));
    tmp.path()
}

fn abrir(base: &rusqlite::Connection, para: &str, id: &str, de: &str) {
    relay_log::compromiso::abrir(
        base,
        para,
        id,
        de,
        ABIERTA,
        None,
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");
}

fn lanzamiento(inbox: &std::path::Path, id: &str, sesion: &str, estado: &str, ticket: &str) {
    use std::io::Write;
    let dir = inbox.join(".lanzar");
    std::fs::create_dir_all(&dir).expect("lanzar");
    let mut log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("log"))
        .expect("log");
    writeln!(
        log,
        r#"{{"id": "{id}", "session": "{sesion}", "status": "{estado}", "ticket": "{ticket}"}}"#,
    )
    .expect("line");
}

fn recibo(inbox: &std::path::Path, pid: &str, ticket: &str, estado: &str) {
    let dir = inbox.join(".lanzar");
    std::fs::create_dir_all(&dir).expect("lanzar");
    std::fs::write(
        dir.join(format!("{pid}.delivery")),
        serde_json::json!({"id": pid, "ticket": ticket, "status": estado}).to_string(),
    )
    .expect("receipt");
}

fn recibo_archivado(inbox: &std::path::Path, pid: &str, ticket: &str, estado: &str) {
    let dir = inbox.join(".lanzar").join("archivo").join("2026");
    std::fs::create_dir_all(&dir).expect("archivo");
    std::fs::write(
        dir.join(format!("{pid}.delivery")),
        serde_json::json!({"id": pid, "ticket": ticket, "status": estado}).to_string(),
    )
    .expect("archived receipt");
}

fn cierre_de(base: &rusqlite::Connection, para: &str, id: &str) -> Option<String> {
    base.query_row(
        "SELECT cierre FROM compromiso WHERE para = ?1 AND id = ?2",
        rusqlite::params![para, id],
        |f| f.get(0),
    )
    .expect("cierre")
}

fn mensajes(inbox: &std::path::Path, buzon: &str) -> Vec<String> {
    relay_notify::mailbox::Mailbox::new(inbox, buzon)
        .and_then(|m| m.messages())
        .expect("mailbox")
        .into_iter()
        .map(|m| m.text)
        .collect()
}

#[test]
fn motor_closes_obligations_of_finished_devs_without_escalating() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    abrir(&base, "PM-rust", "M-2676", "dev-GATE");
    abrir(&base, "PM-rust", "M-2677", "dev-OTRO");
    abrir(&base, "PM-rust", "M-2678", "dev-ARCH");
    abrir(&base, "PM-rust", "M-2679", "dev-SOLO");
    // No live attempt behind any of them: a terminal receipt over a standing
    // record, a discarded record, an archived terminal receipt, no record.
    lanzamiento(inbox, "P1", "ses-vieja", "lanzado", "GATE");
    recibo(inbox, "P1", "GATE", "descartado");
    lanzamiento(inbox, "P2", "ses-otra", "descartado", "OTRO");
    lanzamiento(inbox, "P3", "ses-arch", "lanzado", "ARCH");
    recibo_archivado(inbox, "P3", "ARCH", "cerrado");

    let t0 = epoch_of(ABIERTA).expect("epoch");
    let terminado = |de: &str| dev_terminado(inbox, de);
    let reporte = pasar(&base, inbox, t0 + 3 * PLAZO_SECS, &Roles, &terminado).expect("pass");

    assert!(
        relay_log::compromiso::abiertos(&base)
            .expect("rows")
            .is_empty(),
        "finished-dev obligations stay open"
    );
    for id in ["M-2676", "M-2677", "M-2678", "M-2679"] {
        assert_eq!(
            cierre_de(&base, "PM-rust", id).as_deref(),
            Some("solicitante terminado"),
            "{id}"
        );
    }
    assert_eq!(reporte.escalados, 0, "nothing escalated: {reporte:?}");
    assert!(
        mensajes(inbox, "PM-rust").is_empty() && mensajes(inbox, "claude").is_empty(),
        "the motor wrote a reminder or an escalation"
    );
    assert!(
        reporte
            .lineas
            .iter()
            .any(|l| l.contains("solicitante terminado")),
        "{:?}",
        reporte.lineas
    );
}

#[test]
fn motor_keeps_reminding_a_live_dev() {
    let _fondo = fondo_ocupado();
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    abrir(&base, "PM-x", "M-8", "dev-VIVO");
    lanzamiento(inbox, "P9", "ses-viva", "lanzado", "VIVO");

    let t0 = epoch_of(ABIERTA).expect("epoch");
    let terminado = |de: &str| dev_terminado(inbox, de);
    let reporte = pasar(&base, inbox, t0 + PLAZO_SECS, &Roles, &terminado).expect("pass");

    assert_eq!(
        relay_log::compromiso::abiertos(&base).expect("rows").len(),
        1,
        "a live obligation closed"
    );
    assert_eq!(cierre_de(&base, "PM-x", "M-8"), None, "closed: {reporte:?}");
    assert_eq!(mensajes(inbox, "PM-x").len(), 1, "{reporte:?}");
    assert!(
        mensajes(inbox, "claude").is_empty(),
        "nothing escalated yet: {reporte:?}"
    );
}

/// The R1 bug: any terminal receipt of the ticket closed the obligation,
/// even with a newer attempt still running. The engine predicate only sees
/// the live attempt, so the row stays open.
#[test]
fn motor_keeps_obligation_open_when_a_newer_attempt_is_still_live() {
    let _fondo = fondo_ocupado();
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    abrir(&base, "PM-x", "M-9", "dev-T5");
    // Old attempt already discarded (terminal receipt); new one running.
    lanzamiento(inbox, "P4", "ses-vieja", "descartado", "T5");
    recibo(inbox, "P4", "T5", "descartado");
    lanzamiento(inbox, "P5", "ses-viva-2", "lanzado", "T5");

    let t0 = epoch_of(ABIERTA).expect("epoch");
    let terminado = |de: &str| dev_terminado(inbox, de);
    let reporte = pasar(&base, inbox, t0 + PLAZO_SECS, &Roles, &terminado).expect("pass");

    assert_eq!(
        relay_log::compromiso::abiertos(&base).expect("rows").len(),
        1,
        "a live obligation closed on an old receipt: {reporte:?}"
    );
    assert_eq!(cierre_de(&base, "PM-x", "M-9"), None, "{reporte:?}");
    assert_eq!(mensajes(inbox, "PM-x").len(), 1, "{reporte:?}");
    assert!(
        mensajes(inbox, "claude").is_empty(),
        "nothing escalated yet: {reporte:?}"
    );
}

#[test]
fn dev_terminado_matches_the_send_refusal() {
    let _fondo = fondo_ocupado();
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    assert!(!dev_terminado(inbox, "claude"));
    assert!(!dev_terminado(inbox, "PM-x"));
    // No launch record: nobody to answer, same as the send refusal.
    assert!(dev_terminado(inbox, "dev-SIN-SESION"));
    lanzamiento(inbox, "P2", "ses-muerta", "descartado", "OTRO");
    assert!(dev_terminado(inbox, "dev-OTRO"));
    lanzamiento(inbox, "P9", "ses-viva", "lanzado", "VIVO");
    assert!(!dev_terminado(inbox, "dev-VIVO"));
}
