//! FUENTE-UNICA-S2 step 2: hand ticket decisions as `ticket.decidido`
//! events (characterization of the new store: latest per ticket wins).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_log::{
    conectar, decision::TICKET_DECIDIDO, latest_ticket_decisions, record_ticket_decision, ruta_db,
};
use tempfile::tempdir;

fn base() -> (tempfile::TempDir, rusqlite::Connection) {
    let dir = tempdir().unwrap();
    let raiz = dir.path().to_path_buf();
    let conexion = conectar(&ruta_db(&raiz)).unwrap();
    (dir, conexion)
}

#[test]
fn the_latest_decision_per_ticket_wins() {
    let (_dir, mut conexion) = base();
    record_ticket_decision(
        &mut conexion,
        "T-1",
        "dropped",
        "superseded by T-2",
        "2026-12-10T00:00:00Z",
        "PM-x",
        "status.marcar#1",
    )
    .unwrap();
    record_ticket_decision(
        &mut conexion,
        "T-1",
        "pending",
        "reactivado: trabajo retoma",
        "2026-12-11T00:00:00Z",
        "PM-x",
        "status.marcar#2",
    )
    .unwrap();
    record_ticket_decision(
        &mut conexion,
        "T-2",
        "deferred",
        "",
        "2026-12-11T01:00:00Z",
        "PM-y",
        "status.marcar#3",
    )
    .unwrap();
    let decisiones = latest_ticket_decisions(&conexion).unwrap();
    assert_eq!(decisiones.len(), 2);
    let t1 = &decisiones["T-1"];
    assert_eq!(t1.state, "pending");
    assert_eq!(t1.note, "reactivado: trabajo retoma");
    assert_eq!(t1.actor, "PM-x");
    assert_eq!(decisiones["T-2"].state, "deferred");
    assert_eq!(decisiones["T-2"].note, "");
}

#[test]
fn decisions_are_append_only_events_with_the_ticket_as_pedido() {
    let (_dir, mut conexion) = base();
    record_ticket_decision(
        &mut conexion,
        "T-9",
        "returned",
        "revise el informe",
        "2026-12-10T00:00:00Z",
        "PM-x",
        "status.marcar#9",
    )
    .unwrap();
    let (pedido, _tipo, datos): (String, String, String) = conexion
        .query_row(
            "SELECT pedido, tipo, datos FROM eventos WHERE tipo = ?1",
            [TICKET_DECIDIDO],
            |f| Ok((f.get(0)?, f.get(1)?, f.get(2)?)),
        )
        .unwrap();
    assert_eq!(pedido, "T-9");
    let datos: serde_json::Value = serde_json::from_str(&datos).unwrap();
    assert_eq!(datos["ticket"], "T-9");
    assert_eq!(datos["state"], "returned");
    assert_eq!(datos["note"], "revise el informe");
}

#[test]
fn an_empty_log_has_no_decisions() {
    let (_dir, conexion) = base();
    assert!(latest_ticket_decisions(&conexion).unwrap().is_empty());
}
