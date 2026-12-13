//! FUENTE-UNICA-S8 characterization: open PM lines answer from the
//! `lineas` table of `eventos.db` (the frozen `.lineas/*.json` record
//! only fills lines opened before the cut, and the table wins per name),
//! and the gate `modo` is the generated column of the gate event row —
//! including on a database migrated from schema version 4.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use serde_json::json;

fn valor<T>(r: Result<T, relay_log::Error>) -> T {
    r.unwrap()
}

#[test]
fn the_table_line_wins_over_the_frozen_file_and_legacy_files_still_answer() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let dir = root.join(".lineas");
    std::fs::create_dir_all(&dir).unwrap();
    // Frozen legacy record for x (pre-cut shape) and one for y, file only.
    std::fs::write(
        dir.join("x.json"),
        json!({"linea": "x", "pm": "PM-file", "project": "/p", "branch": "pm/x"}).to_string(),
    )
    .unwrap();
    std::fs::write(
        dir.join("y.json"),
        json!({"linea": "y", "pm": "PM-y", "project": "/p", "branch": "pm/y"}).to_string(),
    )
    .unwrap();
    // The table row for x is the truth now.
    let en_tabla = json!({"linea": "x", "pm": "PM-db", "project": "/p", "branch": "pm/x"});
    valor(relay_log::lineas::record_at(root, &en_tabla));

    let base = relay_log::lineas::connection_for(root).expect("db");
    let todas = relay_log::consultas::lineas_todas(Some(&base), root);
    let por_nombre = |n: &str| {
        todas
            .iter()
            .find(|v| v.get("linea").and_then(|v| v.as_str()) == Some(n))
            .cloned()
    };
    assert_eq!(por_nombre("x").unwrap()["pm"], json!("PM-db"));
    assert_eq!(por_nombre("y").unwrap()["pm"], json!("PM-y"));
    assert_eq!(todas.len(), 2, "one row per line: {todas:?}");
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
