//! Single token source readers (TOKENS-FUENTE-UNICA): one row per message.
#![forbid(unsafe_code)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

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

/// One assistant line of a Claude Code transcript (only the keys the reader
/// needs, plus a content block it must skip).
fn claude_line(id: &str, ts: &str, sidechain: bool, n: i64) -> String {
    format!(
        r#"{{"type":"assistant","timestamp":"{ts}","isSidechain":{sidechain},"uuid":"u-{id}-{n}","message":{{"id":"{id}","content":[{{"type":"text","text":"x"}}],"usage":{{"input_tokens":{n},"output_tokens":{o},"cache_read_input_tokens":{r},"cache_creation_input_tokens":{w}}}}}}}"#,
        o = 2 * n,
        r = 3 * n,
        w = 4 * n,
    )
}

/// METRICAS-TOKENS-CLAUDE (a): two main messages (one split over two lines
/// with the same id, counted once), one sub-agent message under
/// `subagents/`, and lines outside the window or without usage that never
/// count.
#[test]
fn claude_usage_sums_main_and_subagent_messages_once() {
    use relay_harness::fuente_tokens::{claude_project_folder, claude_usage};
    let root = tempfile::tempdir().unwrap();
    let repo = std::path::Path::new("/w/my.repo");
    assert_eq!(claude_project_folder(repo), "-w-my-repo");
    let dir = root.path().join("projects").join("-w-my-repo");
    std::fs::create_dir_all(dir.join("ses-1").join("subagents")).unwrap();
    let main = [
        claude_line("m1", "2026-12-19T10:00:00.000Z", false, 1),
        claude_line("m1", "2026-12-19T10:00:00.500Z", false, 1),
        claude_line("m2", "2026-12-19T11:00:00Z", false, 10),
        claude_line("old", "2026-12-01T11:00:00Z", false, 1_000),
        r#"{"type":"user","timestamp":"2026-12-19T10:00:00Z","message":{"role":"user","content":"usage"}}"#.to_string(),
    ];
    std::fs::write(dir.join("ses-1.jsonl"), main.join("\n") + "\n").unwrap();
    std::fs::write(
        dir.join("ses-1").join("subagents").join("agent-a.jsonl"),
        claude_line("s1", "2026-12-19T10:30:00Z", false, 100) + "\n",
    )
    .unwrap();
    let start = relay_core::tiempo::parsear_iso("2026-12-18T00:00:00Z").unwrap();
    let end = relay_core::tiempo::parsear_iso("2026-12-20T00:00:00Z").unwrap();
    let read = claude_usage(root.path(), repo, start, end);
    assert_eq!(read.scope, "my.repo");
    assert!(read.unread.is_empty(), "{:?}", read.unread);
    let total = |side: bool| {
        read.messages
            .iter()
            .filter(|m| m.sidechain == side)
            .fold((0, 0, 0, 0, 0), |a, m| {
                (
                    a.0 + 1,
                    a.1 + m.input,
                    a.2 + m.output,
                    a.3 + m.cache_read,
                    a.4 + m.cache_write,
                )
            })
    };
    assert_eq!(total(false), (2, 11, 22, 33, 44));
    assert_eq!(total(true), (1, 100, 200, 300, 400));
}

/// METRICAS-TOKENS-CLAUDE (b): a file that cannot be read is reported with
/// its reason and the readable ones still count.
#[test]
fn claude_usage_reports_an_unreadable_file_without_aborting() {
    use relay_harness::fuente_tokens::claude_usage;
    let root = tempfile::tempdir().unwrap();
    let repo = std::path::Path::new("/w/r");
    let dir = root.path().join("projects").join("-w-r");
    std::fs::create_dir_all(&dir).unwrap();
    // Invalid UTF-8 makes the line reader fail on this file only.
    std::fs::write(dir.join("a-bad.jsonl"), b"\xff\xfe\n").unwrap();
    std::fs::write(
        dir.join("b-good.jsonl"),
        claude_line("m1", "2026-12-19T10:00:00Z", false, 5) + "\n",
    )
    .unwrap();
    let start = relay_core::tiempo::parsear_iso("2026-12-18T00:00:00Z").unwrap();
    let end = relay_core::tiempo::parsear_iso("2026-12-20T00:00:00Z").unwrap();
    let read = claude_usage(root.path(), repo, start, end);
    assert_eq!(read.messages.len(), 1);
    assert_eq!(read.unread.len(), 1);
    assert!(
        read.unread[0].starts_with("a-bad.jsonl: "),
        "{:?}",
        read.unread
    );
}

/// The Claude root follows `CLAUDE_CONFIG_DIR`, else `$HOME/.claude`.
#[test]
fn claude_root_prefers_the_config_dir() {
    use relay_harness::fuente_tokens::claude_root;
    struct Env(Vec<(&'static str, &'static str)>);
    impl relay_core::entorno::Entorno for Env {
        fn var(&self, nombre: &str) -> Option<String> {
            self.0
                .iter()
                .find(|(k, _)| *k == nombre)
                .map(|(_, v)| v.to_string())
        }
    }
    assert_eq!(
        claude_root(&Env(vec![("HOME", "/h"), ("CLAUDE_CONFIG_DIR", "/c")])),
        Some(std::path::PathBuf::from("/c"))
    );
    assert_eq!(
        claude_root(&Env(vec![("HOME", "/h")])),
        Some(std::path::PathBuf::from("/h/.claude"))
    );
    assert_eq!(claude_root(&Env(vec![])), None);
}
