//! FUENTE-UNICA-S8 characterization: the gate `modo` is the generated
//! column of the gate event row, including on a database migrated from
//! schema version 4; and a base that still has the retired `lineas` table
//! opens and reads whole.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use serde_json::json;

fn valor<T>(r: Result<T, relay_log::Error>) -> T {
    r.unwrap()
}

#[test]
fn gate_modo_filters_by_the_column_also_after_migrating_a_v4_base() {
    // A version-4 database: eventos without the generated `modo` column,
    // one gate row already carrying modo in its payload.
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    std::fs::create_dir_all(root.join(".relay")).unwrap();
    let ruta = relay_log::ruta_db(root);
    {
        let vieja = rusqlite::Connection::open(&ruta).unwrap();
        vieja.execute_batch(
            "CREATE TABLE eventos(
               id INTEGER PRIMARY KEY AUTOINCREMENT,
               pedido TEXT NOT NULL,
               intento TEXT,
               tipo TEXT NOT NULL,
               datos TEXT NOT NULL,
               actor TEXT NOT NULL,
               ts TEXT NOT NULL,
               origen TEXT NOT NULL UNIQUE,
               ticket TEXT GENERATED ALWAYS AS (COALESCE(json_extract(datos, '$.ticket'), pedido)) STORED,
               pr INTEGER GENERATED ALWAYS AS (CAST(json_extract(datos, '$.pr') AS INTEGER)) STORED
             );
             PRAGMA user_version = 4;",
        )
        .unwrap();
        let fila = json!({"tree": "T1", "modo": "completa", "fallos": ["a.b.c"]});
        vieja.execute(
            "INSERT INTO eventos(pedido, tipo, datos, actor, ts, origen)
             VALUES('gate:T1', 'gate.finished', ?1, 'gate', '2026-12-01T00:00:00Z', 'gate.finished:1')",
            [fila.to_string()],
        )
        .unwrap();
    }
    // conectar migrates (version 4 < 5): the column is born from datos.
    let base = valor(relay_log::conectar(&ruta));
    let completas = valor(relay_log::consultas::gate_rows_modo(&base, "completa"));
    assert_eq!(completas.len(), 1);
    assert_eq!(completas[0]["modo"], json!("completa"));
    assert!(valor(relay_log::consultas::gate_rows_modo(&base, "incremental")).is_empty());
    // And rows recorded after the migration filter by the same column.
    let mut base = base;
    valor(relay_log::gate::registrar(
        &mut base,
        &json!({"tree": "T2", "modo": "incremental", "fallos": []}),
    ));
    let inc = valor(relay_log::consultas::gate_rows_modo(&base, "incremental"));
    assert_eq!(inc.len(), 1);
    assert_eq!(inc[0]["tree"], json!("T2"));
}

#[test]
fn a_base_with_the_retired_lineas_table_opens_and_keeps_every_row() {
    let tablas = "SELECT COUNT(*) FROM sqlite_master WHERE name = 'lineas'";
    let tmp = tempfile::tempdir().unwrap();
    let ruta = relay_log::ruta_db(tmp.path());
    let base = valor(relay_log::conectar(&ruta));
    let nuevas: i64 = base.query_row(tablas, [], |f| f.get(0)).unwrap();
    assert_eq!(nuevas, 0, "a new base has no `lineas`");
    drop(base);
    // The current version (no migration runs) and an older one (it does).
    for version in [relay_log::esquema::VERSION_ESQUEMA, 8] {
        let vieja = rusqlite::Connection::open(&ruta).unwrap();
        vieja
            .execute_batch(&format!(
                r#"CREATE TABLE IF NOT EXISTS lineas(
                     nombre TEXT PRIMARY KEY, datos TEXT NOT NULL, ts TEXT NOT NULL);
                   INSERT OR REPLACE INTO lineas VALUES('l-1', '{{}}', 't');
                   INSERT OR REPLACE INTO outbox VALUES('P-9:EnRevision->PrAbierta:po', 'po',
                     '{{"pedido":"P-9","tipo":"PrAbierta","destinatario":"po"}}', NULL);
                   PRAGMA user_version = {version};"#
            ))
            .unwrap();
        drop(vieja);
        let base = valor(relay_log::conectar(&ruta));
        let linea: String = base
            .query_row("SELECT nombre FROM lineas", [], |f| f.get(0))
            .unwrap();
        assert_eq!(linea, "l-1", "version {version}");
        let aviso: (String, Option<String>) = base
            .query_row("SELECT destinatario, entregado_ts FROM outbox", [], |f| {
                Ok((f.get(0)?, f.get(1)?))
            })
            .unwrap();
        assert_eq!(aviso, ("po".to_string(), None), "version {version}");
    }
}
