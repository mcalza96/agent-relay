//! OBLIGACION-DEV-TERMINADO: an obligation asked by a dev whose receipt
//! already ended (discarded, delivered, closed) closes instead of reminding
//! and escalating forever; anything else reminds like before.
#![allow(clippy::expect_used)]

use relay_avisos::drenar::{pasar, Ejecutor};
use relay_avisos::encargos::{solicitante_terminado, PLAZO_SECS};
use relay_avisos::obligaciones::epoch_of;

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

fn abrir(base: &rusqlite::Connection, para: &str, id: &str, de: &str) {
    relay_log::encargos::abrir(base, para, id, de, ABIERTA, None).expect("open");
}

fn recibo(inbox: &std::path::Path, nombre: &str, ticket: &str, estado: &str) {
    let dir = inbox.join(".lanzar");
    std::fs::create_dir_all(&dir).expect("lanzar");
    std::fs::write(
        dir.join(nombre),
        serde_json::json!({"id": nombre, "ticket": ticket, "status": estado}).to_string(),
    )
    .expect("receipt");
}

fn cierre_de(base: &rusqlite::Connection, para: &str, id: &str) -> Option<String> {
    base.query_row(
        "SELECT cierre FROM encargos WHERE para = ?1 AND id = ?2",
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
    abrir(&base, "PM-rust", "M-2676", "dev-PY-CUT-GATE-R1");
    abrir(&base, "PM-rust", "M-2677", "dev-OTRO");
    abrir(&base, "PM-rust", "M-2678", "dev-ARCH");
    // The ticket may carry the receipt with or without the `-R<n>` rework
    // suffix; `entregado` counts as terminal too.
    recibo(inbox, "P1.delivery", "PY-CUT-GATE", "descartado");
    recibo(inbox, "P2.delivery", "OTRO", "entregado");
    let archivo = inbox.join(".lanzar").join("archivo").join("2026");
    std::fs::create_dir_all(&archivo).expect("archivo");
    std::fs::write(
        archivo.join("P3.delivery"),
        serde_json::json!({"id": "P3", "ticket": "ARCH", "status": "cerrado"}).to_string(),
    )
    .expect("archived receipt");

    let t0 = epoch_of(ABIERTA).expect("epoch");
    let reporte = pasar(&base, inbox, t0 + 3 * PLAZO_SECS, &Roles).expect("pass");

    assert!(
        relay_log::encargos::abiertos(&base)
            .expect("rows")
            .is_empty(),
        "finished-dev obligations stay open"
    );
    for id in ["M-2676", "M-2677", "M-2678"] {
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
fn motor_keeps_reminding_when_the_requester_is_not_a_finished_dev() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    abrir(&base, "PM-x", "M-7", "claude");
    abrir(&base, "PM-x", "M-8", "dev-SIN-RECIBO");
    recibo(inbox, "P9.delivery", "VIVO", "lanzado");

    let t0 = epoch_of(ABIERTA).expect("epoch");
    let reporte = pasar(&base, inbox, t0 + PLAZO_SECS, &Roles).expect("pass");

    assert_eq!(
        relay_log::encargos::abiertos(&base).expect("rows").len(),
        2,
        "a live obligation closed"
    );
    assert_eq!(mensajes(inbox, "PM-x").len(), 2, "{reporte:?}");
    assert!(
        mensajes(inbox, "claude").is_empty(),
        "nothing escalated yet: {reporte:?}"
    );
}

#[test]
fn finished_check_only_fires_on_a_terminal_receipt() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    assert!(!solicitante_terminado(inbox, "claude"));
    assert!(!solicitante_terminado(inbox, "PM-x"));
    assert!(!solicitante_terminado(inbox, "dev-SIN-RECIBO"));
    recibo(inbox, "P9.delivery", "VIVO", "lanzado");
    assert!(!solicitante_terminado(inbox, "dev-VIVO"));
    recibo(inbox, "P10.delivery", "FIN", "delivered");
    assert!(solicitante_terminado(inbox, "dev-FIN"));
    assert!(solicitante_terminado(inbox, "dev-FIN--PM-x--20261210-1"));
}
