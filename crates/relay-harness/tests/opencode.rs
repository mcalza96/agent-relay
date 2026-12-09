//! The opencode contract run (RUST-91A): the real [`OpencodeHarness`]
//! over a throwaway store and a fake opencode service, plus the session
//! detail over the same store (same path, merged cases).
//!
//! The fake doubles the CLI surface the port drives (`opencode api ...`,
//! the seam `wakeup/sessions.py::api` runs): a shell script in place of
//! the binary records every call, and [`ServicioFalso`] fails on demand.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::os::unix::fs::PermissionsExt;

use relay_harness::detalle;
use relay_harness::harness_opencode::{CliApi, OpencodeHarness};
use relay_harness::sesion::Opencode;
use relay_harness::testkit::{verificar_contrato, ServicioFalso};
use relay_harness::Harness;
use rusqlite::Connection;

/// Throwaway opencode store preloaded as the contract requires, plus the
/// detail rows `ses-1` (old mirror) and `ses-new` (new tables) carry.
fn tienda() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let ruta = dir.path().join("opencode.db");
    let db = Connection::open(&ruta).unwrap();
    db.execute_batch(
        "create table session_v2 (id text primary key, parent_id text, title text, \
         directory text, time_archived integer, time_busy integer, time_idle integer, \
         tokens_input integer, tokens_cache_read integer, tokens_output integer, \
         tokens_reasoning integer);
         create table session_message (id integer primary key, session_id text, type text, \
         time_created integer, time_updated integer, data text);
         create table session (id text primary key);
         create table message (id text primary key, session_id text, time_created integer, \
         time_updated integer, data text);
         create table part (message_id text, session_id text, data text);",
    )
    .unwrap();
    let sesion = |id: &str, padre: Option<&str>, ocupado: i64, libre: i64| {
        db.execute(
            "insert into session_v2 (id, parent_id, time_busy, time_idle, tokens_input, \
             tokens_cache_read, tokens_output, tokens_reasoning) \
             values (?1, ?2, ?3, ?4, 11, 22, 33, 44)",
            rusqlite::params![id, padre, ocupado, libre],
        )
        .unwrap();
    };
    // Contract fixture: buzon-1 -> ses-1 (free), ses-ocupada busy,
    // ses-quieta free, ses-caida failed, ses-libre plain.
    sesion("ses-1", None, 10, 20);
    sesion("ses-ocupada", None, 30, 20);
    sesion("ses-quieta", None, 5, 9);
    sesion("ses-caida", None, 1, 2);
    sesion("ses-libre", None, 1, 2);
    let idle = |sid: &str, data: &str, t: i64| {
        db.execute(
            "insert into session_message (session_id, type, data, time_created, time_updated) \
             values (?1, 'idle', ?2, ?3, ?3)",
            rusqlite::params![sid, data, t],
        )
        .unwrap();
    };
    idle("ses-1", r#"{"outcome":"succeeded"}"#, 7);
    idle(
        "ses-caida",
        r#"{"outcome":"failed","error":{"message":"boom"}}"#,
        7,
    );
    idle("ses-libre", r#"{"outcome":"succeeded"}"#, 7);
    db.execute(
        "insert into session_message (session_id, type, data, time_created, time_updated) \
         values ('ses-1', 'compaction', '{}', 1700000000000, 1700000000000)",
        [],
    )
    .unwrap();
    // Old-mirror detail rows for ses-1: one assistant turn with a read.
    db.execute(
        "insert into session_message (session_id, type, data, time_created, time_updated) \
         values ('ses-1', 'assistant', \
         '{\"content\":[{\"type\":\"tool\",\"tool\":\"read\", \
         \"state\":{\"status\":\"ok\",\"input\":{\"filePath\":\"/r/a.py\"},\"output\":\"hola\"}}]}', 8, 8)",
        [],
    )
    .unwrap();
    // New tables for ses-new: one assistant turn with tokens and a tool.
    db.execute("insert into session values ('ses-new')", [])
        .unwrap();
    db.execute(
        "insert into message values ('m1', 'ses-new', 9, 10, \
         '{\"role\":\"assistant\",\"tokens\":{\"total\":100,\"input\":60,\"output\":40}}')",
        [],
    )
    .unwrap();
    db.execute(
        "insert into message values ('m2', 'ses-new', 11, 12, \
         '{\"role\":\"user\",\"summary\":{\"title\":\"compacto\"}}')",
        [],
    )
    .unwrap();
    db.execute(
        "insert into part values ('m1', 'ses-new', \
         '{\"type\":\"tool\",\"tool\":\"bash\",\"state\":{\"status\":\"ok\", \
         \"input\":{\"command\":\"ls\"},\"output\":\"f\"}}')",
        [],
    )
    .unwrap();
    (dir, ruta)
}

/// Fake `opencode` binary: records every argv line, answers `{"data":{}}`.
fn binario_falso(dir: &tempfile::TempDir) -> std::path::PathBuf {
    let registro = dir.path().join("llamadas.log");
    let guion = dir.path().join("opencode-falso.sh");
    std::fs::write(
        &guion,
        format!(
            "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\n' \"$a\" >> '{}'; done\nprintf '{{\"data\":{{}}}}'\n",
            registro.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&guion, std::fs::Permissions::from_mode(0o755)).unwrap();
    guion
}

#[test]
fn el_contrato_pasa_con_opencode_y_servicio_falso() {
    let (dir, ruta) = tienda();
    let guion = binario_falso(&dir);
    let registro = dir.path().join("llamadas.log");

    // Bindings through the registry file (creating and foreign entries ignored).
    let inbox = dir.path().join("inbox");
    std::fs::create_dir(&inbox).unwrap();
    std::fs::write(
        inbox.join(".pm-sessions.json"),
        r#"{"buzon-1": {"id": "ses-1"},
            "otro": {"id": "ses-quieta", "creating": true},
            "ajeno": {"id": "ses-libre", "harness": "claude"}}"#,
    )
    .unwrap();
    let mut harness = OpencodeHarness::nuevo(Opencode::en(&ruta), Box::new(CliApi::nuevo(&guion)))
        .con_no_despertable("ses-quieta")
        .con_registro(&inbox)
        .con_sesion("buzon-1", "ses-1");
    // The registry alone binds buzon-1 too; the explicit binding pins it.
    assert_eq!(
        harness.encontrar_sesion("buzon-1").as_deref(),
        Some("ses-1")
    );

    // Criterion 1: the shared contract passes over the real adapter.
    assert_eq!(
        verificar_contrato("opencode", &mut harness),
        Vec::<String>::new()
    );
    let llamadas = std::fs::read_to_string(&registro).unwrap();
    for esperado in ["aviso-1", "aviso-3", "delivery", "queue"] {
        assert!(
            llamadas.contains(esperado),
            "falta {esperado} en:\n{llamadas}"
        );
    }
    assert!(
        !llamadas.contains("aviso-2"),
        "el turno ocupado no se interfiere:\n{llamadas}"
    );

    // Same path: quota and service errors read as unsent, never raised.
    for falla in [
        "Error: Usage limit reached for today",
        "Error: network down",
    ] {
        let mut con_fallo = OpencodeHarness::nuevo(
            Opencode::en(&ruta),
            Box::new(ServicioFalso::que_falla(falla)),
        )
        .con_sesion("buzon-1", "ses-1");
        assert!(
            !con_fallo.entregar("ses-1", "aviso"),
            "falla del servicio ({falla}) tenia que leerse como no enviado"
        );
    }

    // Same store: the old mirror reads turns, tools and row totals.
    let viejo = detalle::detalle(&ruta, "ses-1").unwrap();
    assert_eq!(viejo.compactaciones, 1);
    assert_eq!(
        viejo.totales,
        Some(detalle::Totales {
            entrada: Some(11),
            cache: Some(22),
            salida: Some(33),
            razonamiento: Some(44),
        })
    );
    assert_eq!(viejo.turnos.len(), 1);
    assert_eq!(viejo.turnos[0].herramientas.len(), 1);
    let tool = &viejo.turnos[0].herramientas[0];
    assert_eq!(tool.herramienta, "read");
    assert_eq!(tool.bytes, 4);
    assert_eq!(tool.detalle.archivo.as_deref(), Some("/r/a.py"));
    assert!(tool.detalle.sin_rango);

    // Same store: the new tables read per-turn context and compactions.
    let nuevo = detalle::detalle(&ruta, "ses-new").unwrap();
    assert_eq!(nuevo.compactaciones, 1);
    assert_eq!(nuevo.turnos.len(), 1);
    assert_eq!(nuevo.turnos[0].contexto, Some(100));
    assert_eq!(nuevo.turnos[0].entrada, Some(60));
    assert_eq!(nuevo.turnos[0].herramientas.len(), 1);
    assert_eq!(nuevo.turnos[0].herramientas[0].herramienta, "bash");
    assert_eq!(
        detalle::contexto(&ruta, "ses-new"),
        Some(100),
        "el contexto sale del ultimo mensaje assistant"
    );

    // Same store: an unknown session is unknown, not empty.
    assert!(matches!(
        detalle::detalle(&ruta, "ses-nadie"),
        Err(detalle::Error::Desconocida(_))
    ));
}
