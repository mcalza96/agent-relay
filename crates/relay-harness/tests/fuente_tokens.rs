//! Single token source readers (TOKENS-FUENTE-UNICA): one row per message.
#![forbid(unsafe_code)]

use relay_harness::fuente_tokens::{opencode_messages, ClaudeReader};
use rusqlite::Connection;
use std::collections::BTreeSet;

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

fn linea_claude(uuid: &str, sid: &str, ts: &str, modelo: &str, uso: &str) -> String {
    format!(
        "{{\"type\":\"assistant\",\"uuid\":\"{uuid}\",\"sessionId\":\"{sid}\",\
         \"timestamp\":\"{ts}\",\"message\":{{\"model\":\"{modelo}\",\"usage\":{uso}}}}}"
    )
}

#[test]
fn claude_reads_one_row_per_assistant_line_and_grows_incrementally() {
    let dir = tempfile::tempdir().unwrap();
    let raiz = dir.path().join("projects");
    std::fs::create_dir_all(raiz.join("proj")).unwrap();
    let ruta = raiz.join("proj").join("sesion.jsonl");
    std::fs::write(
        &ruta,
        format!(
            "{}\n{}\n{}\n",
            linea_claude(
                "u1",
                "ses-c",
                "2026-12-05T10:10:27.069Z",
                "claude-opus-5-5",
                r#"{"input_tokens":2,"cache_read_input_tokens":0,"output_tokens":23}"#
            ),
            r#"{"type":"user","sessionId":"ses-c","timestamp":"2026-12-05T10:10:26.160Z"}"#,
            linea_claude(
                "u2",
                "ses-c",
                "2026-12-05T10:11:27.000Z",
                "claude-haiku-5-5",
                r#"{"input_tokens":5,"output_tokens":9}"#
            ),
        ),
    )
    .unwrap();
    let mut lector = ClaudeReader::en(&raiz);
    let wanted: BTreeSet<String> = BTreeSet::from(["ses-c".to_string()]);
    let filas = lector.mensajes(&wanted);
    // The user line and the line without a complete trio never count.
    assert_eq!(filas.len(), 1, "{filas:?}");
    assert_eq!(filas[0].model.as_deref(), Some("claude-opus-5-5"));
    assert_eq!(
        (filas[0].input, filas[0].cache, filas[0].output),
        (2, 0, 23)
    );
    // Appended bytes are parsed on the next refresh; old rows stay cached.
    use std::io::Write as _;
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(&ruta)
        .unwrap();
    writeln!(
        f,
        "{}",
        linea_claude(
            "u3",
            "ses-c",
            "2026-12-05T10:12:27.000Z",
            "claude-haiku-5-5",
            r#"{"input_tokens":1,"cache_read_input_tokens":4,"output_tokens":2}"#
        )
    )
    .unwrap();
    drop(f);
    let filas = lector.mensajes(&wanted);
    assert_eq!(filas.len(), 2, "{filas:?}");
    assert!(filas.iter().any(|f| f.id == "u3" && f.cache == 4));
    // Sessions nobody asked for stay out.
    assert!(lector
        .mensajes(&BTreeSet::from(["otra".to_string()]))
        .is_empty());
}

/// The disk cursor lets a new process skip what is already read: a second
/// reader restored from disk answers from the cache without reopening the
/// files, then only parses what was appended afterwards.
#[test]
fn claude_cursor_survives_a_new_process() {
    let dir = tempfile::tempdir().unwrap();
    let raiz = dir.path().join("projects");
    std::fs::create_dir_all(raiz.join("proj")).unwrap();
    let ruta = raiz.join("proj").join("sesion.jsonl");
    std::fs::write(
        &ruta,
        format!(
            "{}\n",
            linea_claude(
                "u1",
                "ses-c",
                "2026-12-05T10:10:27.069Z",
                "claude-opus-5-5",
                r#"{"input_tokens":2,"cache_read_input_tokens":0,"output_tokens":23}"#
            ),
        ),
    )
    .unwrap();
    let cache = dir.path().join("relay").join("claude-tokens.json");
    let wanted: BTreeSet<String> = BTreeSet::from(["ses-c".to_string()]);
    let mut lector = ClaudeReader::en(&raiz);
    let primeras = lector.mensajes(&wanted);
    assert_eq!(primeras.len(), 1, "{primeras:?}");
    assert!(lector.dirty());
    lector.save(&cache);
    assert!(!lector.dirty());
    assert!(cache.is_file(), "the cursor is persisted under .relay/");

    // A corrupt cache reads as an empty reader (cold start from the live
    // files), never an error.
    std::fs::write(dir.path().join("rota.json"), "not json").unwrap();
    let mut roto = ClaudeReader::with_cache(&raiz, &dir.path().join("rota.json"));
    assert_eq!(roto.mensajes(&wanted), primeras);

    // Make the source unreadable: the restored reader must still answer
    // from disk without reopening it.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&ruta, std::fs::Permissions::from_mode(0o000)).unwrap();
    }
    let mut nuevo = ClaudeReader::with_cache(&raiz, &cache);
    let restauradas = nuevo.mensajes(&wanted);
    assert_eq!(restauradas, primeras, "a new process rereads nothing");
    assert!(
        !nuevo.dirty(),
        "no file was parsed: cursor and rows came from disk"
    );

    // Growth after the restore is still picked up incrementally.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&ruta, std::fs::Permissions::from_mode(0o644)).unwrap();
    }
    use std::io::Write as _;
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(&ruta)
        .unwrap();
    writeln!(
        f,
        "{}",
        linea_claude(
            "u2",
            "ses-c",
            "2026-12-05T10:11:27.000Z",
            "claude-haiku-5-5",
            r#"{"input_tokens":1,"cache_read_input_tokens":4,"output_tokens":2}"#
        )
    )
    .unwrap();
    drop(f);
    let crecidas = nuevo.mensajes(&wanted);
    assert_eq!(crecidas.len(), 2, "{crecidas:?}");
    assert!(crecidas.iter().any(|f| f.id == "u2" && f.cache == 4));
    assert!(nuevo.dirty());
    nuevo.save(&cache);

    // A third process sees both rows without parsing the whole file again.
    let mut tercero = ClaudeReader::with_cache(&raiz, &cache);
    let filas = tercero.mensajes(&wanted);
    assert_eq!(filas, crecidas);
    assert!(!tercero.dirty());
}

/// A shrunk file (rotation) is re-read from the start, even by a reader
/// restored from disk.
#[test]
fn claude_cursor_rereads_a_rotated_file() {
    let dir = tempfile::tempdir().unwrap();
    let raiz = dir.path().join("projects");
    std::fs::create_dir_all(raiz.join("proj")).unwrap();
    let ruta = raiz.join("proj").join("sesion.jsonl");
    let cache = dir.path().join("claude-tokens.json");
    let wanted: BTreeSet<String> = BTreeSet::from(["ses-c".to_string()]);
    std::fs::write(
        &ruta,
        format!(
            "{}\n{}\n",
            linea_claude(
                "u1",
                "ses-c",
                "2026-12-05T10:10:27.069Z",
                "claude-opus-5-5",
                r#"{"input_tokens":2,"cache_read_input_tokens":0,"output_tokens":23}"#
            ),
            linea_claude(
                "u2",
                "ses-c",
                "2026-12-05T10:11:27.000Z",
                "claude-haiku-5-5",
                r#"{"input_tokens":5,"cache_read_input_tokens":1,"output_tokens":9}"#
            ),
        ),
    )
    .unwrap();
    let mut lector = ClaudeReader::en(&raiz);
    assert_eq!(lector.mensajes(&wanted).len(), 2);
    lector.save(&cache);
    // Rotation: the file shrinks to one fresh line.
    std::fs::write(
        &ruta,
        format!(
            "{}\n",
            linea_claude(
                "u3",
                "ses-c",
                "2026-12-05T10:12:27.000Z",
                "claude-haiku-5-5",
                r#"{"input_tokens":7,"cache_read_input_tokens":2,"output_tokens":3}"#
            ),
        ),
    )
    .unwrap();
    let mut nuevo = ClaudeReader::with_cache(&raiz, &cache);
    let filas = nuevo.mensajes(&wanted);
    assert_eq!(filas.len(), 1, "{filas:?}");
    assert_eq!(filas[0].id, "u3");
}
