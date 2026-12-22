//! Session observation over a throwaway opencode store, and the `_idle` rule.

#![allow(clippy::unwrap_used, clippy::expect_used)]
use relay_harness::sesion::{
    exigir_terminada, Activas, Estado, NoObservada, ObservarSesion, Opencode,
};
use rusqlite::Connection;

type Row<'a> = (&'a str, Option<i64>, Option<i64>, Option<i64>);

fn store(rows: &[Row]) -> (tempfile::TempDir, Opencode) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("opencode.db");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(
        "create table session_v2 (id text primary key, parent_id text, title text, \
         directory text, time_archived integer, time_busy integer, time_idle integer);",
    )
    .unwrap();
    for (id, archived, busy, idle) in rows {
        db.execute(
            "insert into session_v2 (id, time_archived, time_busy, time_idle) values (?1, ?2, ?3, ?4)",
            rusqlite::params![id, archived, busy, idle],
        )
        .unwrap();
    }
    (dir, Opencode::en(path))
}

#[test]
fn opencode_reads_dead_idle_and_busy_from_session_v2() {
    let (_dir, oc) = store(&[
        ("archived", Some(5), Some(9), Some(1)),
        ("idle", None, Some(10), Some(20)),
        ("busy", None, Some(30), Some(20)),
        ("new", None, None, None),
    ]);
    assert_eq!(oc.estado("archived"), Ok(Estado::Muerta));
    assert_eq!(oc.estado("idle"), Ok(Estado::Inactiva));
    assert_eq!(oc.estado("busy"), Ok(Estado::Ocupada));
    assert_eq!(oc.estado("new"), Ok(Estado::Inactiva));
    assert_eq!(oc.estado("missing"), Ok(Estado::Muerta));
}

#[test]
fn a_busy_dev_session_without_its_live_run_is_not_running() {
    let (dir, _) = store(&[]);
    let path = dir.path().join("opencode.db");
    let db = Connection::open(&path).unwrap();
    for (id, titulo) in [
        ("huerfana", "dev A [A--PM-x--1]"),
        ("viva", "dev B [B--PM-x--2]"),
        ("pm", "PM-x"),
    ] {
        db.execute(
            "insert into session_v2 (id, title, time_busy, time_idle) values (?1, ?2, 30, 20)",
            rusqlite::params![id, titulo],
        )
        .unwrap();
    }
    let oc = Opencode::en(&path).con_procesos(Some(vec![
        "/bin/opencode-real run --model m --title dev B [B--PM-x--2] --format json".into(),
    ]));
    assert_eq!(oc.estado("huerfana"), Ok(Estado::Inactiva));
    assert_eq!(oc.estado("viva"), Ok(Estado::Ocupada));
    assert_eq!(oc.estado("pm"), Ok(Estado::Ocupada));
    let sin_ps = Opencode::en(&path);
    assert_eq!(sin_ps.estado("huerfana"), Ok(Estado::Ocupada));
}

/// 2026-12-17: the wake resumed a dev through `opencode serve`, so its turn
/// had no `opencode run` of its own; the turn read orphaned and the motor
/// told the PM nobody worked the ticket while the dev was committing.
#[test]
fn a_dev_turn_resumed_through_a_service_older_than_the_turn_is_running() {
    let (dir, _) = store(&[]);
    let path = dir.path().join("opencode.db");
    let db = Connection::open(&path).unwrap();
    db.execute(
        "insert into session_v2 (id, title, time_busy, time_idle) \
         values ('reanudada', 'dev A [A--PM-x--1]', 30000, 20000)",
        [],
    )
    .unwrap();
    let sin_corrida = || Opencode::en(&path).con_procesos(Some(Vec::new()));
    assert_eq!(
        sin_corrida().con_servicio(Some(10_000)).estado("reanudada"),
        Ok(Estado::Ocupada),
        "the service started before the turn: the turn may run there"
    );
    assert_eq!(
        sin_corrida().con_servicio(Some(40_000)).estado("reanudada"),
        Ok(Estado::Inactiva),
        "a service restarted after the turn began lost that turn"
    );
    assert_eq!(
        sin_corrida().con_servicio(None).estado("reanudada"),
        Ok(Estado::Inactiva),
        "no service and no run: orphaned"
    );
}

/// A row the store cannot hand over is no answer. Skipping it read the
/// session as missing, so a running dev looked dead.
#[test]
fn a_row_that_fails_to_read_is_not_observed() {
    let (dir, _) = store(&[]);
    let path = dir.path().join("opencode.db");
    let db = Connection::open(&path).unwrap();
    db.execute(
        "insert into session_v2 (id, title, time_busy, time_idle) \
         values ('rota', 'dev A [A--PM-x--1]', 'not a number', 1)",
        [],
    )
    .unwrap();
    assert!(Opencode::en(&path).estado("rota").is_err());
}

/// 2026-12-21 (ORIGEN-EN-LA-ESCRITURA, #2288): a dev turn that began after
/// the service started lost it (an aborted tool, a restart) yet read busy
/// for hours. The service's own list decides: not listed and quiet reads
/// idle; listed, unanswered, recent or with a live run stays busy.
#[test]
fn a_dev_turn_the_service_does_not_list_is_idle() {
    let (dir, _) = store(&[]);
    let path = dir.path().join("opencode.db");
    let db = Connection::open(&path).unwrap();
    let reciente = relay_core::entorno::epoch_now_millis() - 1_000;
    db.execute(
        "insert into session_v2 (id, title, time_busy, time_idle) values \
         ('cortada', 'dev A [A--PM-x--1]', 30000, 20000), \
         ('reciente', 'dev B [B--PM-x--1]', ?1, 20000)",
        [reciente],
    )
    .unwrap();
    let con = |corridas: Vec<String>, activas: Activas| {
        Opencode::en(&path)
            .con_procesos(Some(corridas))
            .con_servicio(Some(10_000))
            .con_activas(activas)
    };
    let nadie = || Activas::Fijas(Some(Vec::new()));
    assert_eq!(
        con(Vec::new(), nadie()).estado("cortada"),
        Ok(Estado::Inactiva),
        "not listed by the service, no run, quiet: the turn is gone"
    );
    assert_eq!(
        con(Vec::new(), Activas::Fijas(Some(vec!["cortada".into()]))).estado("cortada"),
        Ok(Estado::Ocupada),
        "the service runs it: busy"
    );
    assert_eq!(
        con(Vec::new(), Activas::Fijas(None)).estado("cortada"),
        Ok(Estado::Ocupada),
        "the service did not answer: fail-closed"
    );
    assert_eq!(
        con(
            vec!["opencode run --title dev A [A--PM-x--1]".into()],
            nadie()
        )
        .estado("cortada"),
        Ok(Estado::Ocupada),
        "a live run carries its title: busy"
    );
    assert_eq!(
        con(Vec::new(), nadie()).estado("reciente"),
        Ok(Estado::Ocupada),
        "a turn that wrote a moment ago is not judged by the list"
    );
}

/// A reader built while the dev's CLI ran keeps that run in its photo
/// forever: the resumed turn that later dies without writing idle
/// still reads busy through it. A fresh photo re-reads the live runs —
/// the CLI is gone — and the same dead turn reads idle.
#[test]
fn una_foto_fresca_olvida_la_corrida_del_cli_ya_cerrado() {
    let (dir, _) = store(&[]);
    let path = dir.path().join("opencode.db");
    let titulo = "dev FOTO-FRESCA-PRUEBA-9q7 [FOTO--PM-x--9]";
    let db = Connection::open(&path).unwrap();
    db.execute(
        "insert into session_v2 (id, title, time_busy, time_idle) values \
         ('reanudada-sin-idle', ?1, 30000, 20000)",
        [titulo],
    )
    .unwrap();
    drop(db);
    let congelada = Opencode::en(&path).con_procesos(Some(vec![format!(
        "opencode run --model m --title {titulo} --format json"
    )]));
    assert_eq!(
        congelada.estado("reanudada-sin-idle"),
        Ok(Estado::Ocupada),
        "la foto congelada al arrancar el vigía aún lista la corrida muerta"
    );
    assert_eq!(
        congelada.con_foto_fresca().estado("reanudada-sin-idle"),
        Ok(Estado::Inactiva),
        "la foto fresca ya no lista el CLI cerrado: el turno murió sin idle"
    );
}

#[test]
fn a_store_without_the_table_or_file_is_not_observed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("opencode.db");
    Connection::open(&path)
        .unwrap()
        .execute_batch("create table otra (x)")
        .unwrap();
    assert!(Opencode::en(&path).estado("s").is_err());
    assert!(Opencode::en(dir.path().join("falta.db"))
        .estado("s")
        .is_err());
}

struct Fixed(Result<Estado, NoObservada>);

impl ObservarSesion for Fixed {
    fn estado(&self, _: &str) -> Result<Estado, NoObservada> {
        self.0.clone()
    }
}

#[test]
fn idle_rule_lets_finished_sessions_through_and_stops_busy_ones() {
    for e in [Estado::Muerta, Estado::Inactiva] {
        assert_eq!(exigir_terminada(&Fixed(Ok(e)), "s", false, false), Ok(()));
    }
    let busy = Fixed(Ok(Estado::Ocupada));
    assert!(exigir_terminada(&busy, "s", false, false)
        .unwrap_err()
        .contains("terminada/idle"));
    assert!(exigir_terminada(&busy, "s", true, true)
        .unwrap_err()
        .contains("repite cuando termine"));
}

#[test]
fn an_unobserved_session_passes_only_when_delivered_or_reaped() {
    let blind = Fixed(Err(NoObservada("sin base".into())));
    assert_eq!(exigir_terminada(&blind, "s", true, false), Ok(()));
    assert_eq!(exigir_terminada(&blind, "s", false, true), Ok(()));
    assert!(exigir_terminada(&blind, "s", false, false)
        .unwrap_err()
        .contains("sin base"));
}

#[test]
fn only_a_failed_or_interrupted_last_idle_turn_reports_its_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("opencode.db");
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch("create table session_message (session_id text, type text, data text, time_created integer);").unwrap();
    let row = |sid: &str, kind: &str, data: &str, t: i64| {
        db.execute(
            "insert into session_message values (?1, ?2, ?3, ?4)",
            rusqlite::params![sid, kind, data, t],
        )
        .unwrap();
    };
    row(
        "a",
        "idle",
        r#"{"outcome":"failed","error":{"message":"boom"}}"#,
        1,
    );
    row(
        "b",
        "idle",
        r#"{"outcome":"failed","error":{"message":"old"}}"#,
        1,
    );
    row("b", "idle", r#"{"outcome":"ok"}"#, 2);
    row("c", "idle", r#"{"outcome":"failed"}"#, 1);
    row("d", "idle", r#"{"outcome":"failed","error":"text"}"#, 1);
    row("e", "text", r#"{"outcome":"failed"}"#, 1);
    // `Session interrupted: user` aborts the turn as `interrupted`, never
    // `failed`: the reap still sees the dead dev.
    row(
        "g",
        "idle",
        r#"{"outcome":"interrupted","error":{"message":"Session interrupted: user"}}"#,
        1,
    );
    row("h", "idle", r#"{"outcome":"interrupted"}"#, 1);
    row(
        "f",
        "idle",
        &format!(r#"{{"outcome":"failed","x":"{}"}}"#, "z".repeat(300 * 1024)),
        1,
    );
    let o = relay_harness::sesion::Opencode::en(&path);
    let r = |s| o.ultimo_fallo(s);
    assert_eq!(
        [
            r("a"),
            r("b"),
            r("c"),
            r("d"),
            r("e"),
            r("f"),
            r("g"),
            r("h"),
            r("zz")
        ],
        [
            Some("boom".into()),
            None,
            Some("unknown error".into()),
            Some("text".into()),
            None,
            None,
            Some("Session interrupted: user".into()),
            Some("session interrupted".into()),
            None
        ]
    );
    assert_eq!(
        relay_harness::sesion::Opencode::en(dir.path().join("no.db")).ultimo_fallo("a"),
        None
    );
}

#[test]
fn a_resumed_session_with_a_turn_in_flight_is_not_dead() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("opencode.db");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(
        "create table session_v2 (id text primary key, parent_id text, title text, \
         directory text, time_archived integer, time_busy integer, time_idle integer);
         create table session_message (session_id text, type text, data text, time_created integer);",
    )
    .unwrap();
    let row = |sid: &str, busy: i64, idle: i64, data: &str| {
        db.execute(
            "insert into session_v2 (id, time_busy, time_idle) values (?1, ?2, ?3)",
            rusqlite::params![sid, busy, idle],
        )
        .unwrap();
        db.execute(
            "insert into session_message values (?1, 'idle', ?2, ?3)",
            rusqlite::params![sid, data, idle],
        )
        .unwrap();
    };
    // Interrupted at 20 and resumed: the new turn started at 30.
    row(
        "reanudada",
        30,
        20,
        r#"{"outcome":"interrupted","error":{"message":"Session interrupted: user"}}"#,
    );
    // Interrupted and nothing after it: the death still reports.
    row("parada", 20, 20, r#"{"outcome":"interrupted"}"#);
    let o = Opencode::en(&path);
    assert_eq!(
        o.ultimo_fallo("reanudada"),
        None,
        "a later turn is in flight"
    );
    assert_eq!(o.ultimo_fallo("parada"), Some("session interrupted".into()));
}

#[test]
fn a_session_that_never_worked_reports_its_last_activity() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("opencode.db");
    let db = Connection::open(&path).unwrap();
    db.execute_batch("create table session_message (session_id text, type text, data text, time_created integer);").unwrap();
    for (sid, kind, data, t) in [
        ("quiet", "user", "{}", 5),
        (
            "shell",
            "assistant",
            r#"{"content":[{"type":"tool","state":{"input":{"command":"ls"}}}]}"#,
            5,
        ),
        ("done", "idle", r#"{"outcome":"succeeded"}"#, 5),
    ] {
        db.execute(
            "insert into session_message values (?1, ?2, ?3, ?4)",
            rusqlite::params![sid, kind, data, t],
        )
        .unwrap();
    }
    let o = Opencode::en(&path);
    assert_eq!(o.sin_trabajo_desde("quiet"), Some(5));
    assert_eq!(o.sin_trabajo_desde("shell"), None);
    assert_eq!(o.sin_trabajo_desde("done"), None);
}

/// Current opencode keeps tool calls in `session_part` and leaves the
/// assistant `content` empty: a long silent command is still a running tool
/// (the watcher must not cut it), and a shell call there means the session
/// worked.
#[test]
fn tool_calls_in_session_part_count_as_running_and_as_work() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("opencode.db");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(
        "create table session_message (session_id text, type text, data text, time_created integer);
         create table session_part (message_id text, session_id text, ordinal integer, type text, \
         call_id text, time_created integer, time_updated integer, data text);",
    )
    .unwrap();
    for (sid, t) in [("build", 7), ("finished", 7)] {
        db.execute(
            "insert into session_message values (?1, 'assistant', '{\"content\":[]}', ?2)",
            rusqlite::params![sid, t],
        )
        .unwrap();
    }
    let parts = [
        (
            "build",
            0,
            10,
            r#"{"type":"tool","name":"shell","state":{"status":"completed","input":{"command":"ls"}}}"#,
        ),
        (
            "build",
            1,
            20,
            r#"{"type":"tool","name":"shell","state":{"status":"running","input":{"command":"cargo build"}}}"#,
        ),
        (
            "finished",
            0,
            10,
            r#"{"type":"tool","name":"shell","state":{"status":"completed","input":{"command":"cargo build"}}}"#,
        ),
    ];
    for (sid, ordinal, t, data) in parts {
        db.execute(
            "insert into session_part values ('m', ?1, ?2, 'tool', null, ?3, ?3, ?4)",
            rusqlite::params![sid, ordinal, t, data],
        )
        .unwrap();
    }
    let o = Opencode::en(&path);
    assert_eq!(
        o.herramienta_en_curso("build"),
        Some(("shell".to_string(), 20))
    );
    assert_eq!(o.herramienta_en_curso("finished"), None);
    assert_eq!(o.sin_trabajo_desde("finished"), None);
}

/// The last dev text the watcher names in its `[bloqueo]`: the newest
/// assistant message's text parts; when that content is empty (current
/// stores), the newest text part of an assistant message — a newer user
/// text part (the prompt itself) never reads as the dev's last text.
#[test]
fn ultimo_texto_asistente_reads_message_content_then_text_parts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("opencode.db");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(
        "create table session_message (id text primary key, session_id text, type text, \
         data text, time_created integer);
         create table session_part (message_id text, session_id text, ordinal integer, type text, \
         call_id text, time_created integer, time_updated integer, data text);",
    )
    .unwrap();
    db.execute(
        "insert into session_message values ('m1', 'con-contenido', 'assistant', ?1, 10)",
        rusqlite::params![r#"{"content":[{"type":"text","text":"primero"},{"type":"tool","text":"no"},{"type":"text","text":"segundo"}]}"#],
    )
    .unwrap();
    db.execute(
        "insert into session_message values ('m2', 'con-contenido', 'assistant', \
         '{\"content\":[{\"type\":\"text\",\"text\":\"más nuevo\"}]}', 20)",
        rusqlite::params![],
    )
    .unwrap();
    db.execute(
        "insert into session_message values ('m3', 'solo-partes', 'assistant', '{\"content\":[]}', 10)",
        rusqlite::params![],
    )
    .unwrap();
    db.execute(
        "insert into session_part values ('m3', 'solo-partes', 0, 'text', null, 11, 11, \
         '{\"type\":\"text\",\"text\":\"texto en la parte\"}')",
        rusqlite::params![],
    )
    .unwrap();
    // A newer user prompt: its text part must not win the fallback.
    db.execute(
        "insert into session_message values ('m4', 'solo-partes', 'user', '{}', 30)",
        rusqlite::params![],
    )
    .unwrap();
    db.execute(
        "insert into session_part values ('m4', 'solo-partes', 0, 'text', null, 31, 31, \
         '{\"type\":\"text\",\"text\":\"el prompt del usuario\"}')",
        rusqlite::params![],
    )
    .unwrap();
    let o = Opencode::en(&path);
    assert_eq!(
        o.ultimo_texto_asistente("con-contenido").as_deref(),
        Some("más nuevo")
    );
    assert_eq!(
        o.ultimo_texto_asistente("solo-partes").as_deref(),
        Some("texto en la parte")
    );
    assert_eq!(o.ultimo_texto_asistente("sin-sesion"), None);
}

/// The watcher measures a wake-resumed turn by the store: the newest
/// write across the session's messages and parts.
#[test]
fn ultima_actividad_reads_the_latest_store_write() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("opencode.db");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(
        "create table session_message (id text primary key, session_id text, type text, \
         data text, time_created integer, time_updated integer);
         create table session_part (message_id text, session_id text, ordinal integer, type text, \
         call_id text, time_created integer, time_updated integer, data text);",
    )
    .unwrap();
    db.execute(
        "insert into session_message values ('m1', 'con-actividad', 'assistant', '{}', 10, 15)",
        rusqlite::params![],
    )
    .unwrap();
    db.execute(
        "insert into session_part values ('m1', 'con-actividad', 0, 'text', null, 20, 25, '{}')",
        rusqlite::params![],
    )
    .unwrap();
    db.execute(
        "insert into session_message values ('m2', 'ajena', 'assistant', '{}', 99, 99)",
        rusqlite::params![],
    )
    .unwrap();
    let o = Opencode::en(&path);
    assert_eq!(o.ultima_actividad("con-actividad"), Some(25));
    assert_eq!(o.ultima_actividad("sin-sesion"), None);
}

/// The wake restart reader: only a `tool` part counts. A newer user
/// message (the wake prompt itself), a newer assistant text and a newer
/// synthetic message never move the last tool use.
#[test]
fn ultima_herramienta_ignores_newer_user_and_text_messages() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("opencode.db");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(
        "create table session_message (id text primary key, session_id text, type text, \
         data text, time_created integer, time_updated integer);
         create table session_part (message_id text, session_id text, ordinal integer, type text, \
         call_id text, time_created integer, time_updated integer, data text);",
    )
    .unwrap();
    // The dev's tool use at 20, updated at 25.
    db.execute(
        "insert into session_message values ('m1', 'con-tool', 'assistant', '{}', 10, 15)",
        rusqlite::params![],
    )
    .unwrap();
    db.execute(
        "insert into session_part values ('m1', 'con-tool', 0, 'tool', null, 20, 25, '{}')",
        rusqlite::params![],
    )
    .unwrap();
    // Newer loose model text: activity, not a tool.
    db.execute(
        "insert into session_part values ('m1', 'con-tool', 1, 'text', null, 40, 45, '{}')",
        rusqlite::params![],
    )
    .unwrap();
    // The wake itself: a newer user message, and a newer synthetic one.
    db.execute(
        "insert into session_message values ('m2', 'con-tool', 'user', '{}', 50, 55)",
        rusqlite::params![],
    )
    .unwrap();
    db.execute(
        "insert into session_message values ('m3', 'con-tool', 'synthetic', '{}', 60, 65)",
        rusqlite::params![],
    )
    .unwrap();
    // A session whose only newer write is the user wake: no tool at all.
    db.execute(
        "insert into session_message values ('m4', 'sin-tool', 'user', '{}', 90, 95)",
        rusqlite::params![],
    )
    .unwrap();
    let o = Opencode::en(&path);
    assert_eq!(o.ultima_herramienta("con-tool"), Some(25));
    assert_eq!(o.ultima_herramienta("sin-tool"), None);
    assert_eq!(o.ultima_herramienta("sin-sesion"), None);
}
