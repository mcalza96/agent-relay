//! EVENTOS-T1f + COMPROMISO C1: an `[encargo]` with a declared object moves
//! on a recorded event of that object after its watermark: a PR is done on a
//! new head or its end; a ticket only when integrated, every other change of
//! its requests is progress.
#![allow(clippy::expect_used)]

use relay_log::compromiso::{
    abiertos, abrir, movimiento, objeto_valido, pr_de_objeto, Encargo, Movimiento,
};
use rusqlite::{params, Connection};

const TS: &str = "2026-12-08 18:22 +0000";

fn base(dir: &std::path::Path) -> Connection {
    relay_log::conectar(&relay_log::ruta_db(dir)).expect("db")
}

fn recibo(base: &Connection, pedido: &str, datos: &str) {
    let n: i64 = base
        .query_row("SELECT COUNT(*) FROM eventos", [], |f| f.get(0))
        .expect("count");
    base.execute(
        "INSERT INTO eventos(pedido, tipo, datos, actor, ts, origen)
         VALUES (?1, 'recibo.escrito', ?2, 'test', '2026-12-08T18:30:00Z', ?3)",
        params![pedido, datos, format!("o-{n}")],
    )
    .expect("event");
}

fn uno(base: &Connection, id: &str) -> Encargo {
    abiertos(base)
        .expect("open rows")
        .into_iter()
        .find(|e| e.id == id)
        .expect("row")
}

#[test]
fn only_pr_and_ticket_objects_are_valid() {
    assert!(objeto_valido("pr:1288"));
    assert!(objeto_valido("ticket:RUST-84B-FIRMAS"));
    for malo in [
        "pr:",
        "pr:12a",
        "ticket:",
        "ticket:a b",
        "pr 12",
        "issue:3",
        "1288",
    ] {
        assert!(!objeto_valido(malo), "{malo}");
    }
}

#[test]
fn new_pr_object_shapes_validate_and_parse() {
    for ok in [
        "pr:1288",
        "pr:1288@aaa",
        "pr:owner/app#1288@aaa",
        "pr:o-r.app_1#7@abcdef123456",
    ] {
        assert!(objeto_valido(ok), "{ok}");
    }
    for malo in [
        "pr:",
        "pr:12a",
        "pr:@aaa",
        "pr:#7@aaa",
        "pr:repo#@aaa",
        "pr:repo#7@",
        "pr:0",
        "pr:0@aaa",
        "pr:repo#0@aaa",
        "pr:ow ner/app#7@aaa",
        "pr:repo#7@a a",
        "ticket:",
        "issue:3",
        "1288",
    ] {
        assert!(!objeto_valido(malo), "{malo}");
    }
    assert_eq!(pr_de_objeto("pr:1288"), Some((None, 1288, None)));
    assert_eq!(
        pr_de_objeto("pr:1288@aaa"),
        Some((None, 1288, Some("aaa".to_string())))
    );
    assert_eq!(
        pr_de_objeto("pr:owner/app#7@abc"),
        Some((Some("owner/app".to_string()), 7, Some("abc".to_string())))
    );
    assert_eq!(pr_de_objeto("ticket:X"), None);
    assert_eq!(pr_de_objeto("pr:12a"), None);
}

#[test]
fn a_full_pr_object_opens_with_its_head_and_ignores_other_repos() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let db = base(tmp.path());
    recibo(
        &db,
        "T--1",
        r#"{"status":"delivered","pr":7,"pr_repo":"owner/app","pr_head":"aaa"}"#,
    );
    abrir(
        &db,
        "PM-e",
        "M-1",
        "mergear",
        TS,
        Some("pr:owner/app#7@aaa"),
    )
    .expect("open");
    let e = uno(&db, "M-1");
    assert_eq!(e.head.as_deref(), Some("aaa"), "head comes from the object");
    assert_eq!(
        movimiento(&db, &e).expect("q"),
        Movimiento::Quieto,
        "events before the watermark"
    );

    // Same number, another repo: not this PR.
    recibo(
        &db,
        "T--2",
        r#"{"status":"delivered","pr":7,"pr_repo":"other/repo","pr_head":"bbb"}"#,
    );
    assert_eq!(
        movimiento(&db, &e).expect("q"),
        Movimiento::Quieto,
        "another repo"
    );

    // Same repo, same head rewritten: nothing new.
    recibo(
        &db,
        "T--2",
        r#"{"status":"delivered","pr":7,"pr_repo":"owner/app","pr_head":"aaa"}"#,
    );
    assert_eq!(
        movimiento(&db, &e).expect("q"),
        Movimiento::Quieto,
        "same head"
    );

    // A legacy recibo without a repo still matches by number.
    recibo(
        &db,
        "T--2",
        r#"{"status":"delivered","pr":7,"pr_head":"ccc"}"#,
    );
    assert_eq!(
        movimiento(&db, &e).expect("q"),
        Movimiento::Hecho("pr 7 registrada en ccc".to_string())
    );

    // The close ends it: open past the delivery so the close is first.
    abrir(
        &db,
        "PM-e",
        "M-2",
        "mergear",
        TS,
        Some("pr:owner/app#7@ccc"),
    )
    .expect("open");
    let e = uno(&db, "M-2");
    assert_eq!(e.head.as_deref(), Some("ccc"));
    recibo(
        &db,
        "T--3",
        r#"{"status":"closed","pr":7,"pr_repo":"owner/app","pr_head":"ccc"}"#,
    );
    assert_eq!(
        movimiento(&db, &e).expect("q"),
        Movimiento::Hecho("pr 7 closed (T--3)".to_string())
    );
}

#[test]
fn a_pr_encargo_closes_only_when_a_new_head_registers_or_the_pr_ends() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let db = base(tmp.path());
    recibo(
        &db,
        "T--1",
        r#"{"status":"delivered","pr":1288,"pr_head":"aaa"}"#,
    );
    recibo(&db, "T--1", r#"{"status":"closed","pr":7,"pr_head":"x"}"#);
    abrir(&db, "PM-e", "M-1", "claude", TS, Some("pr:1288")).expect("open");
    abrir(&db, "PM-e", "M-2", "claude", TS, None).expect("open");
    let e = uno(&db, "M-1");
    assert_eq!(e.head.as_deref(), Some("aaa"), "head at opening");
    assert_eq!(
        movimiento(&db, &e).expect("q"),
        Movimiento::Quieto,
        "events before the watermark"
    );

    recibo(
        &db,
        "T--1",
        r#"{"status":"superseded","pr":1288,"pr_head":"aaa"}"#,
    );
    recibo(
        &db,
        "T--1",
        r#"{"status":"delivered","pr":1288,"pr_head":"aaa"}"#,
    );
    recibo(&db, "T--2", r#"{"status":"delivered"}"#);
    recibo(
        &db,
        "U--1",
        r#"{"status":"delivered","pr":12880,"pr_head":"bbb"}"#,
    );
    assert_eq!(
        movimiento(&db, &e).expect("q"),
        Movimiento::Quieto,
        "same head rewritten"
    );

    recibo(
        &db,
        "T--2",
        r#"{"status":"delivered","pr":1288,"pr_head":"bbbbbbbbbbbbbbbb"}"#,
    );
    assert_eq!(
        movimiento(&db, &e).expect("q"),
        Movimiento::Hecho("pr 1288 registrada en bbbbbbbbbbbb".to_string())
    );
    assert_eq!(
        movimiento(&db, &uno(&db, "M-2")).expect("q"),
        Movimiento::Quieto,
        "no object"
    );

    abrir(&db, "PM-e", "M-3", "claude", TS, Some("pr:7")).expect("open");
    let e = uno(&db, "M-3");
    recibo(
        &db,
        "V--1",
        r#"{"status":"discarded","pr":7,"pr_head":"x"}"#,
    );
    assert_eq!(
        movimiento(&db, &e).expect("q"),
        Movimiento::Hecho("pr 7 discarded (V--1)".to_string())
    );
}

#[test]
fn a_pre_rename_table_gains_the_object_columns_on_connect() {
    // COMPROMISO-C2: the old table name migrates in `conectar` (rename +
    // missing columns), keeping its rows.
    let tmp = tempfile::tempdir().expect("tempdir");
    let ruta = relay_log::ruta_db(tmp.path());
    std::fs::create_dir_all(ruta.parent().expect("parent")).expect("dir");
    Connection::open(&ruta)
        .expect("old db")
        .execute_batch(
            "CREATE TABLE encargos(para TEXT NOT NULL, id TEXT NOT NULL, de TEXT NOT NULL,
               abierta_ts TEXT NOT NULL, cerrada_ts TEXT, cierre TEXT, PRIMARY KEY(para, id));
             INSERT INTO encargos(para, id, de, abierta_ts) VALUES ('PM-x', 'M-1', 'c', 't');",
        )
        .expect("pre-rename table");
    let db = base(tmp.path());
    let e = uno(&db, "M-1");
    assert_eq!((e.objeto, e.desde, e.head), (None, 0, None));
    assert_eq!(e.raiz, None);
    abrir(&db, "PM-x", "M-2", "c", TS, Some("pr:1")).expect("open after migration");
    drop(db);
    let db = base(tmp.path());
    assert_eq!(
        uno(&db, "M-2").objeto.as_deref(),
        Some("pr:1"),
        "reconnect is idempotent"
    );
}

#[test]
fn a_ticket_commitment_is_done_only_when_integrated_every_other_step_is_progress() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let db = base(tmp.path());
    recibo(&db, "RUST-9--PM-r--1", r#"{"status":"launching"}"#);
    abrir(&db, "PM-r", "M-4", "claude", TS, Some("ticket:RUST-9")).expect("open");
    let e = uno(&db, "M-4");

    recibo(&db, "RUST-9--PM-r--1", r#"{"status":"launching"}"#);
    recibo(&db, "RUST-9B--PM-r--2", r#"{"status":"launching"}"#);
    assert_eq!(
        movimiento(&db, &e).expect("q"),
        Movimiento::Quieto,
        "same status rewritten or other ticket"
    );

    // A launch, a discard, a dev that ended without delivering: progress.
    for (pedido, status) in [
        ("RUST-9--PM-r--3", "launching"),
        ("RUST-9--PM-r--3", "descartado"),
        ("RUST-9--PM-r--4", "sin_entrega"),
    ] {
        recibo(&db, pedido, &format!(r#"{{"status":"{status}"}}"#));
        let Movimiento::Avance(evento, nota) = movimiento(&db, &uno(&db, "M-4")).expect("q") else {
            panic!("{status} is not progress");
        };
        assert_eq!(nota, format!("ticket RUST-9 {status} ({pedido})"));
        relay_log::compromiso::avanzar(&db, &uno(&db, "M-4"), evento, "2026-12-08 19:00 +0000")
            .expect("advance");
        assert_eq!(
            movimiento(&db, &uno(&db, "M-4")).expect("q"),
            Movimiento::Quieto
        );
    }
    assert_eq!(
        uno(&db, "M-4").progreso_ts.as_deref(),
        Some("2026-12-08 19:00 +0000"),
        "the quiet clock restarts at the progress"
    );

    recibo(&db, "RUST-9--PM-r--5", r#"{"status":"closed"}"#);
    assert_eq!(
        movimiento(&db, &uno(&db, "M-4")).expect("q"),
        Movimiento::Hecho("ticket RUST-9 integrado (RUST-9--PM-r--5)".to_string())
    );
}

#[test]
fn one_ticket_commitment_per_holder_and_an_answer_never_closes_it() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let db = base(tmp.path());
    abrir(&db, "PM-r", "M-1", "lanzador", TS, Some("ticket:RUST-7")).expect("open");
    abrir(&db, "PM-r", "M-2", "claude", TS, Some("ticket:RUST-7")).expect("dedup");
    abrir(&db, "PM-s", "M-3", "claude", TS, Some("ticket:RUST-7")).expect("other holder");
    let ids: Vec<String> = abiertos(&db)
        .expect("rows")
        .into_iter()
        .map(|e| e.id)
        .collect();
    assert_eq!(ids, ["M-1", "M-3"]);

    assert!(
        relay_log::compromiso::responder(&db, "PM-r", "M-1", "respuesta M-9 en x", TS)
            .expect("answer")
    );
    assert_eq!(uno(&db, "M-1").progreso_ts.as_deref(), Some(TS));

    abrir(&db, "PM-r", "M-4", "claude", TS, None).expect("question");
    assert!(
        relay_log::compromiso::responder(&db, "PM-r", "M-4", "respuesta M-10 en x", TS)
            .expect("answer")
    );
    assert!(
        abiertos(&db).expect("rows").iter().all(|e| e.id != "M-4"),
        "an answer still closes a question"
    );
}

fn fila(base: &Connection, id: &str, datos: &str) {
    base.execute(
        "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES (?1, ?2, 'h', '.delivery', 't')",
        params![id, datos],
    )
    .expect("projection row");
}

#[test]
fn a_pr_whose_requests_already_ended_owes_nothing_without_new_events() {
    let dir = tempfile::tempdir().expect("tmp");
    let db = base(dir.path());
    // Merged before the commitment opened: no event after the watermark.
    fila(
        &db,
        "T--PM-r--1",
        r#"{"status":"closed","pr":3,"pr_head":"a328bb5"}"#,
    );
    abrir(&db, "PM-r", "M-1", "gate", TS, Some("pr:3@a328bb5")).expect("open");
    let m = movimiento(&db, &uno(&db, "M-1")).expect("move");
    assert!(
        matches!(m, Movimiento::Hecho(ref n) if n.contains("sin pedido vivo")),
        "{m:?}"
    );
}

#[test]
fn a_live_request_at_the_opening_head_keeps_the_pr_commitment() {
    let dir = tempfile::tempdir().expect("tmp");
    let db = base(dir.path());
    // An earlier request of the same PR was discarded; the live one carries it on.
    fila(
        &db,
        "T--PM-r--1",
        r#"{"status":"descartado","pr":9,"pr_head":"old"}"#,
    );
    fila(
        &db,
        "T--PM-r--2",
        r#"{"status":"delivered","pr":9,"pr_head":"h1"}"#,
    );
    abrir(&db, "PM-r", "M-1", "gate", TS, Some("pr:9@h1")).expect("open");
    assert!(matches!(
        movimiento(&db, &uno(&db, "M-1")).expect("move"),
        Movimiento::Quieto
    ));
    // The live request already registered another head: done.
    abrir(&db, "PM-r", "M-2", "gate", TS, Some("pr:9@h0")).expect("open");
    let m = movimiento(&db, &uno(&db, "M-2")).expect("move");
    assert!(
        matches!(m, Movimiento::Hecho(ref n) if n.contains("registrada en h1")),
        "{m:?}"
    );
}

#[test]
fn a_ticket_already_integrated_in_the_projection_is_done_without_events() {
    let dir = tempfile::tempdir().expect("tmp");
    let db = base(dir.path());
    fila(&db, "RUST-9--PM-r--1", r#"{"status":"closed"}"#);
    abrir(&db, "PM-r", "M-1", "claude", TS, Some("ticket:RUST-9")).expect("open");
    let m = movimiento(&db, &uno(&db, "M-1")).expect("move");
    assert!(
        matches!(m, Movimiento::Hecho(ref n) if n.contains("integrado")),
        "{m:?}"
    );
}

/// A PM's question to the PO on a ticket the PM still owes closes on the
/// PO's answer: the ticket stays with the PM (12-12: NR-ENGINE-TEXTO kept
/// escalating on the PO after its answer). A sender that does not owe the
/// ticket leaves it with the PO as before.
#[test]
fn an_answer_hands_the_ticket_back_to_a_sender_that_still_owes_it() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let db = base(tmp.path());
    abrir(&db, "PM-r", "M-1", "tablero", TS, Some("ticket:RUST-7")).expect("board");
    abrir(&db, "claude", "M-2", "PM-r", TS, Some("ticket:RUST-7")).expect("question");
    abrir(&db, "claude", "M-3", "PM-s", TS, Some("ticket:RUST-8")).expect("other");
    assert!(
        relay_log::compromiso::responder(&db, "claude", "M-2", "respuesta M-9", TS)
            .expect("answer")
    );
    assert!(
        relay_log::compromiso::responder(&db, "claude", "M-3", "respuesta M-10", TS)
            .expect("answer")
    );
    let ids: Vec<String> = abiertos(&db)
        .expect("rows")
        .into_iter()
        .map(|e| e.id)
        .collect();
    assert_eq!(ids, ["M-1", "M-3"]);
}
