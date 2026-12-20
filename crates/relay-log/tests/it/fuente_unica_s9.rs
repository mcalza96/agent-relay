//! FUENTE-UNICA-S9 characterization: the residual `.sesiones/` state
//! (away window, macOS sleep cache, token-sample baseline) answers from
//! the `estado_residual` table of `eventos.db` — including on a database
//! migrated from schema version 5, which keeps its pre-cut rows.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use serde_json::json;

fn valor<T>(r: Result<T, relay_log::Error>) -> T {
    r.unwrap()
}

#[test]
fn residual_state_roundtrips_overwrites_and_deletes_by_key() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    std::fs::create_dir_all(root.join("inbox")).unwrap();

    // Readers never create the base: an absent database answers None.
    assert_eq!(relay_log::estado::leer(root, "away"), None);
    assert!(!relay_log::ruta_db(&root.join("inbox")).exists());

    valor(relay_log::estado::guardar(
        root,
        "away",
        &json!({"until": "2026-12-13T06:00:00-03:00"}).to_string(),
    ));
    assert_eq!(
        relay_log::estado::leer(root, "away").expect("row"),
        json!({"until": "2026-12-13T06:00:00-03:00"}).to_string()
    );

    // Same key replaces; a different key is independent.
    valor(relay_log::estado::guardar(
        root,
        "away",
        &json!({"until": "2026-12-14T06:00:00-03:00"}).to_string(),
    ));
    valor(relay_log::estado::guardar(
        root,
        "reposo",
        "{\"waketime\":\"w\"}",
    ));
    assert_eq!(
        relay_log::estado::leer(root, "away").expect("row"),
        json!({"until": "2026-12-14T06:00:00-03:00"}).to_string()
    );
    assert_eq!(
        relay_log::estado::leer(root, "reposo").expect("row"),
        "{\"waketime\":\"w\"}"
    );

    // Every row under a prefix, for the passes that keep one card per key.
    assert!(relay_log::estado::con_prefijo(root, "motivo:").is_empty());
    valor(relay_log::estado::guardar(
        root,
        "motivo:T-1",
        "{\"desde\":1}",
    ));
    valor(relay_log::estado::guardar(
        root,
        "motivo:T-2",
        "{\"desde\":2}",
    ));
    let motivo = relay_log::estado::con_prefijo(root, "motivo:");
    assert_eq!(motivo.len(), 2);
    assert_eq!(
        motivo.get("motivo:T-2").map(String::as_str),
        Some("{\"desde\":2}")
    );
    assert!(relay_log::estado::con_prefijo(root, "otro:").is_empty());

    valor(relay_log::estado::borrar(root, "away"));
    assert_eq!(relay_log::estado::leer(root, "away"), None);
    assert!(relay_log::estado::leer(root, "reposo").is_some());
}

#[test]
fn residual_state_survives_migrating_a_v5_base() {
    // A version-5 database (pre-S9 schema) with one pedidos row: conectar
    // migrates it to 6, creates `estado_residual` and keeps the old row.
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    std::fs::create_dir_all(root.join(".relay")).unwrap();
    let ruta = relay_log::ruta_db(root);
    {
        let vieja = rusqlite::Connection::open(&ruta).unwrap();
        vieja
            .execute_batch(
                "CREATE TABLE pedidos(
               id TEXT PRIMARY KEY,
               datos TEXT NOT NULL,
               ts TEXT NOT NULL
             );
             INSERT INTO pedidos VALUES('p1', '{}', '2026-12-01T00:00:00Z');
             PRAGMA user_version = 5;",
            )
            .unwrap();
    }
    let base = valor(relay_log::conectar(&ruta));
    let version: i64 = base
        .query_row("PRAGMA user_version", [], |f| f.get(0))
        .unwrap();
    assert_eq!(version, relay_log::esquema::VERSION_ESQUEMA);
    let pedidos: i64 = base
        .query_row("SELECT COUNT(*) FROM pedidos WHERE id = 'p1'", [], |f| {
            f.get(0)
        })
        .unwrap();
    assert_eq!(pedidos, 1);
    valor(relay_log::estado::registrar(
        &base,
        "tokens-muestras",
        "{\"ses_1\":{}}",
        "2026-12-13T00:00:00Z",
    ));
    assert_eq!(
        relay_log::estado::leer(root, "tokens-muestras").expect("row"),
        "{\"ses_1\":{}}"
    );
}
