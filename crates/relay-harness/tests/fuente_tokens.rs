//! Single token source readers (TOKENS-FUENTE-UNICA): one row per message.
#![forbid(unsafe_code)]

use relay_harness::fuente_tokens::opencode_messages;
use rusqlite::Connection;

fn seed_opencode(db: &std::path::Path) {
    let base = Connection::open(db).unwrap();
    base.execute_batch(
        "CREATE TABLE session_v2 (id TEXT PRIMARY KEY, tokens_input INTEGER, \
         tokens_cache_read INTEGER, tokens_output INTEGER, tokens_reasoning INTEGER); \
         CREATE TABLE session_message (id INTEGER PRIMARY KEY, session_id TEXT, type TEXT, \
         time_created INTEGER, time_updated INTEGER, data TEXT); \
         CREATE TABLE message (id TEXT PRIMARY KEY, session_id TEXT, time_created INTEGER, \
         time_updated INTEGER, data TEXT); \
         CREATE TABLE part (message_id TEXT, session_id TEXT, data TEXT);",
    )
    .unwrap();
    base.execute("INSERT INTO session_v2 VALUES ('ses-pm', 0, 0, 0, 0)", [])
        .unwrap();
    // Two models in one session, plus one row without tokens (never counts).
    for (id, creado, datos) in [
        (
            1,
            1_000_000_000_000i64,
            r#"{"model":{"providerID":"opencode-go","id":"m-uno"},"tokens":{"input":10,"output":5,"reasoning":0,"cache":{"read":90,"write":0}}}"#,
        ),
        (
            2,
            1_000_000_100_000i64,
            r#"{"model":{"providerID":"opencode-go","id":"m-dos"},"tokens":{"input":20,"output":6,"reasoning":0,"cache":{"read":80,"write":0}}}"#,
        ),
        (
            3,
            1_000_000_200_000i64,
            r#"{"model":{"providerID":"opencode-go","id":"m-dos"}}"#,
        ),
    ] {
        base.execute(
            "INSERT INTO session_message (id, session_id, type, time_created, time_updated, data) \
             VALUES (?1, 'ses-pm', 'assistant', ?2, ?2, ?3)",
            rusqlite::params![id, creado, datos],
        )
        .unwrap();
    }
    // A session living in the new tables.
    base.execute(
        "INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES \
         ('mm1', 'ses-nueva', 1_000_000_300_000, 1_000_000_300_000, \
          '{\"role\":\"assistant\",\"providerID\":\"openai\",\"modelID\":\"m-tres\", \
           \"tokens\":{\"input\":7,\"output\":3,\"reasoning\":0,\"cache\":{\"read\":40,\"write\":0}}}')",
        [],
    )
    .unwrap();
}

#[test]
fn opencode_reads_one_row_per_message_with_its_model() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("opencode.db");
    seed_opencode(&db);
    let filas = opencode_messages(&db, "ses-pm", None);
    assert_eq!(filas.len(), 2, "{filas:?}");
    assert_eq!(filas[0].model.as_deref(), Some("opencode-go/m-uno"));
    assert_eq!(filas[0].ts, 1_000_000_000.0);
    assert_eq!(
        (filas[0].input, filas[0].cache, filas[0].output),
        (10, 90, 5)
    );
    assert_eq!(filas[1].model.as_deref(), Some("opencode-go/m-dos"));
    // The incremental cursor re-reads the boundary (`>=` overlaps so two
    // messages sharing a millisecond never lose one); the caller dedupes by id.
    let resto = opencode_messages(&db, "ses-pm", Some(1_000_000_100_000));
    assert_eq!(resto.len(), 1, "{resto:?}");
    assert_eq!(resto[0].model.as_deref(), Some("opencode-go/m-dos"));
    // The new tables answer for sessions living there.
    let nuevas = opencode_messages(&db, "ses-nueva", None);
    assert_eq!(nuevas.len(), 1, "{nuevas:?}");
    assert_eq!(nuevas[0].model.as_deref(), Some("openai/m-tres"));
    assert_eq!(
        (nuevas[0].input, nuevas[0].cache, nuevas[0].output),
        (7, 40, 3)
    );
    // Unknown sessions and missing stores read empty, never zero.
    assert!(opencode_messages(&db, "ses-nadie", None).is_empty());
    assert!(opencode_messages(&dir.path().join("falta.db"), "ses-pm", None).is_empty());
}

/// The window sum is exact per session: only matching rows ever leave
/// SQLite, and an empty window reads blind (never zero).
#[test]
fn suma_ventana_is_exact_per_session() {
    use relay_harness::fuente_tokens::suma_ventana;
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("opencode.db");
    seed_opencode(&db);
    // Both old rows in full, only the second in a narrow window, none
    // outside: (10,90,5) + (20,80,6) vs (20,80,6).
    assert_eq!(
        suma_ventana(&db, "ses-pm", 0, 2_000_000_000_000),
        Some((30, 170, 11))
    );
    assert_eq!(
        suma_ventana(&db, "ses-pm", 1_000_000_100_000, 2_000_000_000_000),
        Some((20, 80, 6))
    );
    assert_eq!(suma_ventana(&db, "ses-pm", 0, 999), None);
    assert_eq!(suma_ventana(&db, "ses-nadie", 0, 2_000_000_000_000), None);
    assert_eq!(
        suma_ventana(&db, "ses-nueva", 0, 2_000_000_000_000),
        Some((7, 40, 3))
    );
    assert!(suma_ventana(&dir.path().join("falta.db"), "ses-pm", 0, 1).is_none());
}

/// The window model list matches the window sum: distinct models of the
/// counted rows only (the token-less row names nothing, the new tables
/// answer for sessions living there), empty without a window row.
#[test]
fn modelos_ventana_names_the_window_without_the_rows() {
    use relay_harness::fuente_tokens::modelos_ventana;
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("opencode.db");
    seed_opencode(&db);
    assert_eq!(
        modelos_ventana(&db, "ses-pm", 0, 2_000_000_000_000),
        vec![
            "opencode-go/m-dos".to_string(),
            "opencode-go/m-uno".to_string()
        ]
    );
    assert_eq!(
        modelos_ventana(&db, "ses-pm", 1_000_000_100_000, 2_000_000_000_000),
        vec!["opencode-go/m-dos".to_string()]
    );
    assert!(modelos_ventana(&db, "ses-pm", 0, 999).is_empty());
    assert!(modelos_ventana(&db, "ses-nadie", 0, 2_000_000_000_000).is_empty());
    assert_eq!(
        modelos_ventana(&db, "ses-nueva", 0, 2_000_000_000_000),
        vec!["openai/m-tres".to_string()]
    );
    assert!(modelos_ventana(&dir.path().join("falta.db"), "ses-pm", 0, 1).is_empty());
}
