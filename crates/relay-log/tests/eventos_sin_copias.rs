//! EVENTOS-SIN-COPIAS: events stay small; the log and per-test detail live
//! on disk, receipts keep only what changed, and one migration trims old rows.

#![allow(clippy::expect_used)]

use relay_log::{acotar, esquema, gate};
use rusqlite::Connection;
use serde_json::{json, Value};

const CAP: i64 = 8 * 1024;

fn big_row(log: &str) -> Value {
    let cases: Vec<Value> = (0..3000)
        .map(|i| json!({"id": format!("suite::case_{i}"), "status": if i < 80 { "failed" } else { "passed" }, "out": "x".repeat(40)}))
        .collect();
    json!({
        "pedido": "P-1", "inicio": "2026-12-16T10:00:00Z", "veredicto": "rojo",
        "log": log, "comando": "c ".repeat(2000), "pruebas": cases,
    })
}

fn max_len(base: &Connection) -> i64 {
    base.query_row(
        "SELECT COALESCE(MAX(length(datos)),0) FROM eventos",
        [],
        |f| f.get(0),
    )
    .expect("test")
}

#[test]
fn gate_finished_is_capped_keeps_verdict_failures_and_log_path() {
    let dir = tempfile::tempdir().expect("test");
    let mut base = esquema::conectar(&dir.path().join("eventos.db")).expect("test");
    let log = dir.path().join("run.log");
    std::fs::write(&log, "raw").expect("test");
    let row = big_row(log.to_str().expect("test"));
    gate::registrar(&mut base, &row).expect("test");
    assert!(max_len(&base) <= CAP, "event over cap: {}", max_len(&base));
    let datos: String = base
        .query_row(
            "SELECT datos FROM eventos WHERE tipo='gate.finished'",
            [],
            |f| f.get(0),
        )
        .expect("test");
    let v: Value = serde_json::from_str(&datos).expect("test");
    assert_eq!(v["veredicto"], "rojo");
    assert_eq!(v["log"], log.to_str().expect("test"));
    assert_eq!(v["fallos"].as_array().expect("test").len(), 50);
    assert!(v.get("pruebas").is_none());
    // Readers get the per-test detail back from the sidecar.
    assert_eq!(gate::pruebas_de(&v).len(), 3000);
}

#[test]
fn receipt_delta_keeps_only_changed_keys() {
    let a = json!({"x": 1, "y": "same", "z": [1]});
    let b = json!({"x": 2, "y": "same", "z": [1], "w": true});
    assert_eq!(acotar::delta(&a, &b), json!({"x": 2, "w": true}));
}

#[test]
fn migration_trims_old_rows_below_cap() {
    let dir = tempfile::tempdir().expect("test");
    let ruta = dir.path().join("eventos.db");
    let log = dir.path().join("old.log");
    std::fs::write(&log, "raw").expect("test");
    {
        let base = esquema::conectar(&ruta).expect("test");
        let fat = big_row(log.to_str().expect("test")).to_string();
        let rec1 = json!({"id": "A", "prompt": "p".repeat(3000), "estado": "uno"}).to_string();
        let rec2 = json!({"id": "A", "prompt": "p".repeat(3000), "estado": "dos"}).to_string();
        for (n, (pedido, tipo, datos)) in [
            ("P-1", "gate.finished", fat),
            ("A", "recibo.escrito", rec1),
            ("A", "recibo.escrito", rec2),
            (
                "A",
                "mensaje.enviado",
                json!({"t": "m".repeat(20000)}).to_string(),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            base.execute(
                "INSERT INTO eventos(pedido,intento,tipo,datos,actor,ts,origen) VALUES(?1,NULL,?2,?3,'t','2026-12-16T10:00:00Z',?4)",
                rusqlite::params![pedido, tipo, datos, format!("t:{n}")],
            )
            .expect("test");
        }
        assert!(max_len(&base) > CAP);
        base.execute_batch("PRAGMA user_version = 6;")
            .expect("test");
    }
    let base = esquema::conectar(&ruta).expect("test");
    assert!(max_len(&base) <= CAP, "still over cap: {}", max_len(&base));
    let second: String = base
        .query_row(
            "SELECT datos FROM eventos WHERE tipo='recibo.escrito' ORDER BY id DESC LIMIT 1",
            [],
            |f| f.get(0),
        )
        .expect("test");
    let v: Value = serde_json::from_str(&second).expect("test");
    assert_eq!(v["estado"], "dos");
    assert!(v.get("prompt").is_none(), "unchanged key must be dropped");
}

/// Manual: `EVENTOS_DB_COPIA=<copy> cargo test -- --ignored real_copy`.
#[test]
#[ignore = "needs a copy of the real database"]
fn real_copy_is_trimmed() {
    let ruta = std::env::var("EVENTOS_DB_COPIA").expect("test");
    let base = esquema::conectar(std::path::Path::new(&ruta)).expect("test");
    println!("max(length(datos)) = {}", max_len(&base));
    assert!(max_len(&base) <= CAP);
}

/// The real base was left at 7 by the first migration: `migrar` had already
/// written the version when the trailing `VACUUM` could not finish on a live
/// base, so the trim never ran again. The next open must finish it.
#[test]
fn a_base_left_at_v7_is_trimmed_on_the_next_open() {
    let dir = tempfile::tempdir().expect("test");
    let ruta = dir.path().join("eventos.db");
    let log = dir.path().join("old.log");
    std::fs::write(&log, "raw").expect("test");
    {
        let base = esquema::conectar(&ruta).expect("test");
        let fat = big_row(log.to_str().expect("test")).to_string();
        base.execute(
            "INSERT INTO eventos(pedido,intento,tipo,datos,actor,ts,origen) VALUES('P-1',NULL,'gate.finished',?1,'t','2026-12-16T10:00:00Z','t:1')",
            rusqlite::params![fat],
        )
        .expect("test");
        base.execute_batch("PRAGMA user_version = 7;")
            .expect("test");
    }
    let base = esquema::conectar(&ruta).expect("test");
    assert!(
        max_len(&base) <= CAP,
        "fat row survived: {}",
        max_len(&base)
    );
    let version: i64 = base
        .query_row("PRAGMA user_version", [], |f| f.get(0))
        .expect("test");
    assert_eq!(version, esquema::VERSION_ESQUEMA);
}
