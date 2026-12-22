//! TITULAR-LEE-LA-COLA: whether a dev still holds its ticket is read from
//! the queue table, not from the files beside it.
#![allow(clippy::unwrap_used)]

use relay_avisos::compromiso::Titular;
use relay_engine::efectos_motor::{titular, EfectosMotor};
use serde_json::{json, Value};

/// A gestion inbox with a queue row of ticket `T` in the table, no file.
fn inbox_con_fila(sufijo: &str, datos: &Value) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let inbox = dir.path().join("inbox");
    std::fs::create_dir_all(inbox.join(".lanzar")).unwrap();
    relay_log::conectar(&relay_log::ruta_db(&inbox))
        .unwrap()
        .execute(
            "INSERT INTO recibos(id, datos, huella, sufijo, ts) \
             VALUES('T--1', ?1, 'h', ?2, '2026-12-22T00:00:00Z')",
            rusqlite::params![datos.to_string(), sufijo],
        )
        .unwrap();
    (dir, inbox)
}

/// TITULAR-LEE-LA-COLA: the queue lives in the table; a pending request
/// without a file is a dev that has not started, and its commitment
/// survives the pass.
#[test]
fn a_request_queued_only_in_the_table_keeps_its_dev_and_commitment() {
    let pedido = json!({"id": "T--1", "ticket": "T", "status": "encolado"});
    let (_dir, inbox) = inbox_con_fila(".json", &pedido);
    assert_eq!(titular(&inbox, "dev-T"), Titular::Existe);
    assert_eq!(titular(&inbox, "dev-OTRO"), Titular::Terminado);

    let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).unwrap();
    let abierta = "2026-12-08 15:04 +0000";
    let plazo = relay_log::compromiso::PLAZO_SECS;
    let objeto = Some("ticket:T");
    relay_log::compromiso::abrir(&base, "dev-T", "T--1", "PO", abierta, objeto, plazo).unwrap();
    let ahora = relay_core::epoch_of(abierta).unwrap() + plazo;
    let efectos = EfectosMotor::new(&inbox);
    let tickets = std::collections::BTreeSet::from(["T".to_string()]);
    relay_avisos::drenar::pasar_acotado(&base, &inbox, ahora, &efectos, &|_| false, &tickets)
        .unwrap();
    let cierre: Option<String> = base
        .query_row("SELECT cierre FROM compromiso WHERE id = 'T--1'", [], |f| {
            f.get(0)
        })
        .unwrap();
    assert_eq!(cierre, None, "the commitment stays open");
}

/// TITULAR-LEE-LA-COLA: neither a claim file left by an ended request,
/// nor a blocked request, nor a queued review is a dev about to start.
#[test]
fn leftover_claims_blocked_requests_and_reviews_are_not_a_queued_dev() {
    let cerrado = json!({"id": "T--1", "ticket": "T", "status": "descartado"});
    let (_dir, inbox) = inbox_con_fila(".delivery", &cerrado);
    std::fs::write(
        inbox.join(".lanzar/T--1.json.claim"),
        json!({"id": "T--1", "ticket": "T", "status": "lanzado"}).to_string(),
    )
    .unwrap();
    assert_eq!(relay_log::queue_at(&inbox).len(), 1, "show_queue lists it");
    assert_eq!(titular(&inbox, "dev-T"), Titular::Terminado);

    for (sufijo, datos) in [
        (".json.blocked", json!({"ticket": "T", "status": "blocked"})),
        (".json", json!({"ticket": "T", "rol": "revisor"})),
    ] {
        let (_dir, inbox) = inbox_con_fila(sufijo, &datos);
        assert_eq!(titular(&inbox, "dev-T"), Titular::Terminado, "{datos}");
    }
}

/// TITULAR-LEE-LA-COLA: no launch and no queue is a finished dev; a
/// queue that cannot be read is not.
#[test]
fn an_empty_queue_finishes_the_dev_and_an_unreadable_one_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let inbox = dir.path().join("inbox");
    std::fs::create_dir_all(inbox.join(".lanzar")).unwrap();
    assert_eq!(titular(&inbox, "dev-T"), Titular::Terminado);
    let db = relay_log::ruta_db(&inbox);
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    std::fs::write(&db, "not a database, only text long enough to be read").unwrap();
    assert_eq!(titular(&inbox, "dev-T"), Titular::Existe);
}
