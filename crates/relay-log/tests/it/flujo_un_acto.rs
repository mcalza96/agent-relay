//! FLUJO-UN-ACTO-UN-EVENTO: one stamp format for `eventos.db`.
//!
//! (c) every new event stores its `ts` in UTC with `Z`, whatever offset the
//! caller brought; (d) an old row written with the machine's local offset
//! still orders by the instant it names, not by its text. The store is never
//! edited: the old row stays as written and the reader normalizes it.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::ids::PedidoId;
use relay_log::{conectar, registrar_recibo, ruta_db};
use serde_json::{json, Value};

const ID: &str = "T-FLUJO--PM-test--001";
const COMMIT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn base() -> (tempfile::TempDir, rusqlite::Connection) {
    let d = tempfile::tempdir().unwrap();
    let base = conectar(&ruta_db(d.path())).unwrap();
    (d, base)
}

fn recibo() -> Value {
    json!({"id": ID, "ticket": "T-FLUJO", "branch": "dev/T-FLUJO",
           "base": COMMIT, "intento": "I-1", "session": "ses-1",
           "status": "pending", "commit": COMMIT, "por": "dev-test"})
}

/// (c) A caller stamp with the machine's local offset is stored as UTC `Z`.
#[test]
fn every_new_event_stores_utc_ts_with_z() {
    let (d, mut b) = base();
    let id = PedidoId::nuevo(ID).unwrap();
    registrar_recibo(
        &mut b,
        d.path(),
        &id,
        &recibo(),
        "2026-12-08T00:00:00-03:00",
        "dev-test",
        "test#1",
    )
    .unwrap();
    let ts: String = b
        .query_row("SELECT ts FROM eventos ORDER BY id LIMIT 1", [], |f| {
            f.get(0)
        })
        .unwrap();
    assert_eq!(ts, "2026-12-08T03:00:00Z");
}

/// (d) The old row names 13:00Z, the new one 12:00Z: text order says the
/// opposite (10:00 sorts before 12:00), the instant order wins.
#[test]
fn an_old_local_row_orders_by_its_instant_not_by_its_text() {
    let (_d, b) = base();
    let ins = |origen: &str, ts: &str| {
        b.execute(
            "INSERT INTO eventos(pedido, tipo, datos, actor, ts, origen)
             VALUES(?1, 'Lanzado', '{}', 'x', ?2, ?3)",
            rusqlite::params![ID, ts, origen],
        )
        .unwrap();
    };
    ins("a", "2026-12-19T10:00:00-03:00");
    ins("b", "2026-12-19T12:00:00Z");
    let linea = relay_log::consultas::linea_pedido(&b, ID, 10).unwrap();
    let ts: Vec<&str> = linea["eventos"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["ts"].as_str())
        .collect();
    assert_eq!(ts, ["2026-12-19T12:00:00Z", "2026-12-19T13:00:00Z"]);
}
