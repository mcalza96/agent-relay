//! RELANZAR-MOTIVO: `cause_counts_by_day` groups retired requests by day
//! and closed cause, ignoring rows without a cause.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_log::{cause_counts_by_day, conectar, ruta_db};
use serde_json::json;
use std::collections::BTreeMap;

fn seed(rows: &[(&str, serde_json::Value, &str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let base = conectar(&ruta_db(dir.path())).unwrap();
    for (id, datos, sufijo, ts) in rows {
        base.execute(
            "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES(?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![id, datos.to_string(), "h", sufijo, ts],
        )
        .unwrap();
    }
    dir
}

#[test]
fn counts_causes_per_day_and_ignores_rows_without_a_cause() {
    let dir = seed(&[
        (
            "A",
            json!({"id": "A", "status": "superseded", "causa": "rojo-dev"}),
            ".delivery",
            "2026-12-09T10:00:00Z",
        ),
        (
            "B",
            json!({"id": "B", "status": "discarded", "causa": "rojo-dev"}),
            ".delivery",
            "2026-12-09T11:00:00Z",
        ),
        (
            "C",
            json!({"id": "C", "status": "discarded", "causa": "choque-pr"}),
            ".json.discarded",
            "2026-12-09T12:00:00Z",
        ),
        (
            "D",
            json!({"id": "D", "status": "discarded", "causa": "bug-flujo"}),
            ".delivery",
            "2026-12-10T09:00:00Z",
        ),
        (
            "E",
            json!({"id": "E", "status": "delivered"}),
            ".delivery",
            "2026-12-10T09:00:00Z",
        ),
        (
            "F",
            json!({"id": "F", "status": "discarded", "causa": "libre"}),
            ".delivery",
            "2026-12-10T10:00:00Z",
        ),
    ]);
    let base = conectar(&ruta_db(dir.path())).unwrap();
    let counts = cause_counts_by_day(&base).unwrap();
    let mut expected: BTreeMap<String, BTreeMap<String, i64>> = BTreeMap::new();
    expected.insert(
        "2026-12-09".to_string(),
        BTreeMap::from([("choque-pr".to_string(), 1), ("rojo-dev".to_string(), 2)]),
    );
    expected.insert(
        "2026-12-10".to_string(),
        BTreeMap::from([("bug-flujo".to_string(), 1)]),
    );
    assert_eq!(counts, expected);
}

#[test]
fn an_empty_table_counts_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let base = conectar(&ruta_db(dir.path())).unwrap();
    assert_eq!(cause_counts_by_day(&base).unwrap(), BTreeMap::new());
}
