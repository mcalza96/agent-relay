//! The opencode adapter under its contract and its detail (RUST-91A).
//!
//! One test, merged cases: the contract over the real adapter with the
//! fake service, quota/service errors read as unsent, registry bindings,
//! old-mirror and new-table detail, `contexto`, and the unknown session.

#![allow(clippy::unwrap_used, clippy::expect_used)]
use relay_harness::detalle::{contexto_tokens, Totales};
use relay_harness::harness_opencode::OpencodeHarness;
use relay_harness::testkit::{verificar_contrato, ServicioFalso};
use relay_harness::Harness;
use rusqlite::Connection;

/// Old-mirror assistant content: one `read` tool, 4 output bytes, no range.
const TOOL_READ_VIEJO: &str = r#"{"content":[{"type":"tool","tool":"read","state":{"output":"abcd","input":{"path":"/r/a.py"}}}]}"#;
/// New-table part: the same `read` tool in the `part` shape.
const TOOL_READ_NUEVO: &str =
    r#"{"type":"tool","tool":"read","state":{"output":"abcd","input":{"path":"/r/a.py"}}}"#;
/// New-table part: an `execute` script whose nested MCP call must stay
/// readable to delivery checks through the bounded input text.
const TOOL_EXECUTE_NUEVO: &str = r#"{"type":"tool","tool":"execute","state":{"output":"ok","input":{"code":"await tools.mcview_orient({file: 'src/a.rs'})"}}}"#;

fn tienda() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("opencode.db");
    let c = Connection::open(&db).unwrap();
    c.execute_batch(
        "create table session_v2 (id text primary key, parent_id text, title text, \
         directory text, time_archived integer, time_busy integer, time_idle integer, \
         tokens_input integer, tokens_cache_read integer, tokens_output integer, \
         tokens_reasoning integer); \
         create table session_message (id text primary key, session_id text, type text, \
         time_created integer, time_updated integer, data text); \
         create table session (id text primary key, tokens_input integer, \
         tokens_cache_read integer, tokens_output integer, tokens_reasoning integer); \
         create table message (id text primary key, session_id text, time_created integer, \
         time_updated integer, data text); \
         create table part (message_id text, session_id text, data text); \
         create table session_part (message_id text, session_id text, ordinal integer, \
         type text, data text);",
    )
    .unwrap();
    for (sid, busy, idle) in [
        ("ses-1", Some(10), Some(20)),
        ("ses-ocupada", Some(30), Some(20)),
        ("ses-quieta", None, None),
        ("ses-caida", None, None),
        ("ses-libre", None, None),
    ] {
        c.execute(
            "insert into session_v2 (id, time_busy, time_idle, tokens_input, \
             tokens_cache_read, tokens_output, tokens_reasoning) \
             values (?1, ?2, ?3, 11, 22, 33, 44)",
            rusqlite::params![sid, busy, idle],
        )
        .unwrap();
    }
    let fila = |sid: &str, tipo: &str, creado: i64, data: &str| {
        c.execute(
            "insert into session_message (id, session_id, type, time_created, time_updated, data) \
             values (?5, ?1, ?2, ?3, ?3, ?4)",
            rusqlite::params![sid, tipo, creado, data, format!("{sid}-{tipo}-{creado}")],
        )
        .unwrap();
    };
    fila("ses-1", "assistant", 8, TOOL_READ_VIEJO);
    fila("ses-1", "compaction", 9, "{}");
    fila(
        "ses-caida",
        "idle",
        1,
        r#"{"outcome":"failed","error":{"message":"boom"}}"#,
    );
    c.execute(
        "insert into session (id, tokens_input, tokens_cache_read, tokens_output, \
         tokens_reasoning) values ('sid-nuevo', 11, 22, 33, 44)",
        [],
    )
    .unwrap();
    c.execute(
        "insert into message (id, session_id, time_created, time_updated, data) \
         values ('mm1', 'sid-nuevo', 8, 8, ?1)",
        [r#"{"role":"assistant","tokens":{"input":60,"cache":{"read":22,"write":18},"output":33,"reasoning":44}}"#],
    )
    .unwrap();
    c.execute(
        "insert into message (id, session_id, time_created, time_updated, data) \
         values ('mu1', 'sid-nuevo', 9, 9, ?1)",
        [r#"{"role":"user","summary":{"title":"resumen"}}"#],
    )
    .unwrap();
    c.execute(
        "insert into part (message_id, session_id, data) values ('mm1', 'sid-nuevo', ?1)",
        [TOOL_READ_NUEVO],
    )
    .unwrap();
    c.execute(
        "insert into session (id, tokens_input, tokens_cache_read, tokens_output, \
         tokens_reasoning) values ('sid-exec', 0, 0, 0, 0)",
        [],
    )
    .unwrap();
    c.execute(
        "insert into message (id, session_id, time_created, time_updated, data) \
         values ('mx1', 'sid-exec', 8, 8, ?1)",
        [r#"{"role":"assistant"}"#],
    )
    .unwrap();
    c.execute(
        "insert into part (message_id, session_id, data) values ('mx1', 'sid-exec', ?1)",
        [TOOL_EXECUTE_NUEVO],
    )
    .unwrap();
    // Current opencode family: messages in `session_message`, tool parts in
    // `session_part`.
    c.execute("insert into session_v2 (id) values ('sid-actual')", [])
        .unwrap();
    c.execute(
        "insert into session_message (id, session_id, type, time_created, time_updated, data) \
         values ('sm1', 'sid-actual', 'assistant', 8, 8, ?1)",
        [r#"{"role":"assistant"}"#],
    )
    .unwrap();
    c.execute(
        "insert into session_part (message_id, session_id, ordinal, type, data) \
         values ('sm1', 'sid-actual', 0, 'tool', ?1)",
        [r#"{"type":"tool","name":"shell","state":{"input":{"command":"mcview --orient src/a.rs"}}}"#],
    )
    .unwrap();
    (dir, db)
}

#[test]
fn el_contrato_pasa_con_opencode_y_servicio_falso() {
    let (_dir, db) = tienda();
    let mut h = OpencodeHarness::en(&db)
        .con_registro("buzon-1", "ses-1")
        .con_creando("buzon-viejo", "ses-vieja")
        .con_no_despertable("ses-quieta");

    // The contract over the real adapter, the fake service behind it.
    assert_eq!(verificar_contrato("opencode", &mut h), Vec::<String>::new());

    // Registry bindings: bound, creating, and unknown mailboxes.
    assert_eq!(h.encontrar_sesion("buzon-1").as_deref(), Some("ses-1"));
    assert_eq!(h.encontrar_sesion("buzon-viejo"), None);
    assert_eq!(h.encontrar_sesion("buzon-nadie"), None);

    // Deliveries went out through `session.prompt`; the busy one never sent.
    assert!(h
        .llamadas()
        .contains(&("session.prompt".to_string(), Some("ses-1".to_string()))));
    assert!(!h
        .llamadas()
        .iter()
        .any(|(_, s)| s.as_deref() == Some("ses-ocupada")));

    // Quota and service errors read as unsent; a busy session never sends.
    let mut cuota = OpencodeHarness::en(db.clone()).con_api(ServicioFalso::nuevo().con_error(
        "session.prompt",
        "API error: usage limit reached, retry later",
    ));
    assert!(!cuota.entregar("ses-libre", "hola"));
    let mut caido = OpencodeHarness::en(db.clone())
        .con_api(ServicioFalso::nuevo().con_error("session.prompt", "connection refused"));
    assert!(!caido.entregar("ses-libre", "hola"));
    assert!(!h.entregar("ses-ocupada", "hola"));

    // Old-mirror detail: one turn, one `read` tool, row totals.
    let viejo = h.detalle("ses-1").unwrap();
    assert_eq!(viejo.turnos.len(), 1);
    let t = &viejo.turnos[0];
    assert_eq!((t.k, t.inicio_ms, t.fin_ms), (1, Some(8), Some(8)));
    assert_eq!(t.contexto, None);
    assert_eq!(t.herramientas.len(), 1);
    let hz = &t.herramientas[0];
    assert_eq!(hz.herramienta, "read");
    assert_eq!(hz.bytes, 4);
    assert_eq!(hz.detalle.archivo.as_deref(), Some("/r/a.py"));
    assert!(hz.detalle.sin_rango);
    assert_eq!(viejo.compactaciones, 1);
    assert_eq!(
        viejo.totales,
        Some(Totales {
            entrada: Some(11),
            cache: Some(22),
            salida: Some(33),
            razonamiento: Some(44),
        })
    );

    // New-table detail: per-turn tokens and the same tool shape.
    let nuevo = h.detalle("sid-nuevo").unwrap();
    assert_eq!(nuevo.turnos.len(), 1);
    let t = &nuevo.turnos[0];
    assert_eq!(
        (t.contexto, t.entrada, t.cache, t.salida, t.razonamiento),
        (Some(100), Some(60), Some(22), Some(33), Some(44))
    );
    assert_eq!(t.herramientas.len(), 1);
    assert_eq!(t.herramientas[0].herramienta, "read");
    assert_eq!(nuevo.compactaciones, 1);
    assert_eq!(nuevo.totales, viejo.totales);

    // The `execute` input travels as bounded JSON: a nested MCP call stays
    // visible to a delivery check without a second store reader.
    let exec = h.detalle("sid-exec").unwrap();
    let hx = &exec.turnos[0].herramientas[0];
    assert_eq!(hx.herramienta, "execute");
    let entrada = hx.detalle.entrada.as_deref().unwrap_or("");
    assert!(entrada.contains("mcview_orient"), "{entrada}");
    assert!(entrada.contains("src/a.rs"), "{entrada}");

    // Current family: `session_message` plus `session_part` still delivers
    // the tool call (the reader follows the store opencode writes today).
    let actual = h.detalle("sid-actual").unwrap();
    assert_eq!(actual.turnos.len(), 1);
    let hx = &actual.turnos[0].herramientas[0];
    assert_eq!(hx.herramienta, "shell");
    assert!(
        hx.detalle
            .comando
            .as_deref()
            .unwrap_or("")
            .contains("mcview --orient"),
        "{:?}",
        hx.detalle.comando
    );

    // `contexto`: the bounded last-assistant query plus the single point.
    assert_eq!(h.contexto("sid-nuevo"), Some(100));
    assert_eq!(h.contexto("ses-1"), None);
    assert_eq!(
        contexto_tokens(&serde_json::json!({"total": 100})),
        Some(100)
    );
    assert_eq!(
        contexto_tokens(&serde_json::json!({"input": 60, "cache": {"read": 22, "write": 18}})),
        Some(100)
    );
    assert_eq!(
        contexto_tokens(&serde_json::json!({"input": 60, "cache": {"read": 22}})),
        None
    );

    // Unknown session: unknown everywhere, never busy, never failed.
    assert!(h.detalle("ses-nadie").is_err());
    assert_eq!(h.contexto("ses-nadie"), None);
    assert!(!h.ocupada("ses-nadie"));
    assert_eq!(h.compacto_desde("ses-nadie", 1.0), Some(false));
    assert_eq!(h.sesion_fallida("ses-nadie"), None);
}
