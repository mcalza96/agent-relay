//! EVENTOS-T1f + COMPROMISO C1: an `[encargo]` with a declared object moves
//! on a recorded event of that object after its watermark: a PR is done on a
//! new head or its end; a ticket only when integrated, every other change of
//! its requests is progress.
//!
//! Every event below is written through `registrar_recibo` (never a raw
//! `recibo.escrito` row): the feed `movimiento` reads is exactly what the
//! live path records.
#![allow(clippy::expect_used)]

use relay_core::ids::PedidoId;
use relay_log::compromiso::{
    abiertos, abrir, movimiento, objeto_valido, pr_de_objeto, Encargo, Movimiento,
};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::path::Path;

const TS: &str = "2026-12-08 18:22 +0000";
const BASE: &str = "cccccccccccccccccccccccccccccccccccccccc";
const H1: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const H2: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const H3: &str = "dddddddddddddddddddddddddddddddddddddddd";

fn base(dir: &std::path::Path) -> Connection {
    relay_log::conectar(&relay_log::ruta_db(dir)).expect("db")
}

/// Receipt document with full launch identity: genesis, work, delivery and
/// review steps all derive from it without fill-ins.
fn doc(ticket: &str, pedido: &str, status: &str) -> Value {
    json!({
        "ticket": ticket, "branch": format!("dev/{pedido}"),
        "base": BASE, "intento": "I-1", "session": "ses-1",
        "status": status, "commit": H1, "por": "test",
    })
}

/// One live receipt write through the single writer, like the central
/// writer: the document carries its route (`_ruta`, a suffix carrier) and
/// each step is a complete document, so the keys a previous step carried
/// and this one does not name leave through the explicit removal.
fn escribir(base: &mut Connection, raiz: &Path, pedido: &str, datos: &Value) {
    let id = PedidoId::nuevo(pedido).expect("pedido id");
    let n: i64 = base
        .query_row("SELECT COUNT(*) FROM eventos", [], |f| f.get(0))
        .expect("count");
    let mut datos = datos.clone();
    if let Some(mapa) = datos.as_object_mut() {
        mapa.insert(
            "_ruta".to_string(),
            json!(raiz.join(format!("{pedido}.delivery")).to_string_lossy()),
        );
    }
    let guardado = relay_log::mostrar_recibo(base, raiz, &id).expect("stored row");
    let quitar: Vec<&str> = guardado
        .as_ref()
        .and_then(Value::as_object)
        .map(|previo| {
            previo
                .keys()
                .filter(|c| datos.get(*c).is_none() && !c.starts_with('_'))
                .map(String::as_str)
                .collect()
        })
        .unwrap_or_default();
    relay_log::registrar_recibo_con_quitar(
        base,
        raiz,
        &id,
        &datos,
        &quitar,
        "2026-12-12T00:00:00Z",
        "test",
        &format!("t-{n}"),
    )
    .expect("receipt write");
}

/// One typed engine event (the merge-queue steps receipts never carry).
fn emitir(base: &mut Connection, evento: relay_core::evento::Evento, origen: &str) {
    relay_log::registrar(base, &evento, origen, None).expect("typed event");
}

fn merge_queue(base: &mut Connection, pedido: &str) {
    let id = PedidoId::nuevo(pedido).expect("pedido id");
    let actor = relay_core::evento::Actor::nuevo("test").expect("actor");
    let en = relay_core::evento::Instante::nuevo("2026-12-12T00:00:00Z").expect("instant");
    for (k, evento) in [
        relay_core::evento::Evento::EncoladaMerge {
            pedido: id.clone(),
            actor: actor.clone(),
            en: en.clone(),
        },
        relay_core::evento::Evento::Mergeada {
            pedido: id,
            actor: actor.clone(),
            en,
            nota: None,
        },
    ]
    .iter()
    .enumerate()
    {
        emitir(base, evento.clone(), &format!("m-{k}"));
    }
}

/// No dead receipt event is ever written by the live path.
fn sin_escrito(base: &Connection) {
    let n: i64 = base
        .query_row(
            "SELECT COUNT(*) FROM eventos WHERE tipo = 'recibo.escrito'",
            [],
            |f| f.get(0),
        )
        .expect("count");
    assert_eq!(n, 0, "the live path never emits recibo.escrito");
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
    assert!(objeto_valido("pedido:P-ESC"));
    for malo in [
        "pr:",
        "pr:12a",
        "ticket:",
        "ticket:a b",
        "pedido:",
        "pedido:a b",
        "pr 12",
        "issue:3",
        "1288",
    ] {
        assert!(!objeto_valido(malo), "{malo}");
    }
}

#[test]
fn inherited_red_objects_validate() {
    for ok in [
        "rojo:costos@scripts.tests.test_x.TestC.test_m",
        "rojo:my-proj_1@relay-core::legacy.cubre_todos",
    ] {
        assert!(objeto_valido(ok), "{ok}");
    }
    for malo in [
        "rojo:",
        "rojo:costos",
        "rojo:@test_x",
        "rojo:cos tos@test_x",
        "rojo:costos@",
        "rojo:costos@test x",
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
fn a_new_head_of_the_pr_ends_the_commitment_while_other_repos_stay_quiet() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut db = base(tmp.path());
    // Pedido A opens PR 7 at H1 through the live path.
    for status in ["pending", "lanzado", "en_gate", "verified"] {
        escribir(
            &mut db,
            tmp.path(),
            "T--PM-x--1",
            &doc("T", "T--PM-x--1", status),
        );
    }
    let mut d = doc("T", "T--PM-x--1", "registrado");
    d["pr"] = json!(7);
    d["pr_head"] = json!(H1);
    d["pr_repo"] = json!("owner/app");
    escribir(&mut db, tmp.path(), "T--PM-x--1", &d);

    // A legacy `pr:N` object opens with the head the typed feed names.
    abrir(
        &db,
        "PM-x",
        "M-1",
        "mergear",
        TS,
        Some("pr:owner/app#7"),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");
    let e = uno(&db, "M-1");
    assert_eq!(
        e.head.as_deref(),
        Some(H1),
        "head comes from the typed feed"
    );
    assert_eq!(
        movimiento(&db, &e).expect("q"),
        Movimiento::Quieto,
        "events before the watermark"
    );

    // A payload-only rewrite registers nothing: no event, still quiet.
    let antes: i64 = db
        .query_row("SELECT COUNT(*) FROM eventos", [], |f| f.get(0))
        .expect("count");
    let mut d = doc("T", "T--PM-x--1", "registrado");
    d["pr"] = json!(7);
    d["pr_head"] = json!(H1);
    d["pr_repo"] = json!("owner/app");
    d["reporte"] = json!("informe.md");
    escribir(&mut db, tmp.path(), "T--PM-x--1", &d);
    let despues: i64 = db
        .query_row("SELECT COUNT(*) FROM eventos", [], |f| f.get(0))
        .expect("count");
    assert_eq!(antes, despues, "payload-only writes add no event");
    assert_eq!(
        movimiento(&db, &uno(&db, "M-1")).expect("q"),
        Movimiento::Quieto
    );

    // Same number, another repo: a retry pedido delivering at H2 elsewhere
    // is not this PR.
    // Its documents name their repo from the start: the head it registers
    // is read at write time (COMPROMISO-UNO-POR-OBJETO), not after.
    for status in ["pending", "lanzado"] {
        let mut d = doc("T", "T--PM-x--2", status);
        d["pr_repo"] = json!("other/repo");
        escribir(&mut db, tmp.path(), "T--PM-x--2", &d);
    }
    let mut d = doc("T", "T--PM-x--2", "en_gate");
    d["commit"] = json!(H2);
    d["pr_repo"] = json!("other/repo");
    escribir(&mut db, tmp.path(), "T--PM-x--2", &d);
    let mut d = doc("T", "T--PM-x--2", "verified");
    d["commit"] = json!(H2);
    d["pr_repo"] = json!("other/repo");
    escribir(&mut db, tmp.path(), "T--PM-x--2", &d);
    let mut d = doc("T", "T--PM-x--2", "registrado");
    d["commit"] = json!(H2);
    d["pr"] = json!(7);
    d["pr_head"] = json!(H2);
    d["pr_repo"] = json!("other/repo");
    escribir(&mut db, tmp.path(), "T--PM-x--2", &d);
    assert_eq!(
        movimiento(&db, &uno(&db, "M-1")).expect("q"),
        Movimiento::Quieto,
        "another repo"
    );

    // A returns the order, retries, and delivers at a new head: done.
    // CIERRE-UNICO (2026-12-21): the `Devuelto` itself ends the commitment
    // owed on the returned head, before any new head registers (#2217).
    let mut d = doc("T", "T--PM-x--1", "superseded");
    d["motivo"] = json!("rework");
    escribir(&mut db, tmp.path(), "T--PM-x--1", &d);
    assert_eq!(
        cierre_de(&db, "M-1"),
        Some("hecho: Devuelto (T--PM-x--1)".to_string()),
        "the return closes the returned head's commitment"
    );
    let mut d = doc("T", "T--PM-x--1", "pending");
    d["intento"] = json!("I-2");
    escribir(&mut db, tmp.path(), "T--PM-x--1", &d);
    escribir(
        &mut db,
        tmp.path(),
        "T--PM-x--1",
        &doc("T", "T--PM-x--1", "lanzado"),
    );
    let mut d = doc("T", "T--PM-x--1", "en_gate");
    d["commit"] = json!(H3);
    escribir(&mut db, tmp.path(), "T--PM-x--1", &d);
    // The rework's writes add nothing: the return already closed M-1, and
    // registering H3 does not reopen or rewrite it.
    assert_eq!(
        cierre_de(&db, "M-1"),
        Some("hecho: Devuelto (T--PM-x--1)".to_string())
    );
    sin_escrito(&db);
}

#[test]
fn a_finished_pr_ends_the_commitment() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut db = base(tmp.path());
    // The PR opens before the commitment does: the lookup finds H1.
    for status in ["pending", "lanzado"] {
        escribir(
            &mut db,
            tmp.path(),
            "T--PM-x--1",
            &doc("T", "T--PM-x--1", status),
        );
    }
    escribir(
        &mut db,
        tmp.path(),
        "T--PM-x--1",
        &doc("T", "T--PM-x--1", "en_gate"),
    );
    escribir(
        &mut db,
        tmp.path(),
        "T--PM-x--1",
        &doc("T", "T--PM-x--1", "verified"),
    );
    let mut d = doc("T", "T--PM-x--1", "registrado");
    d["pr"] = json!(7);
    d["pr_head"] = json!(H1);
    d["pr_repo"] = json!("owner/app");
    escribir(&mut db, tmp.path(), "T--PM-x--1", &d);
    abrir(
        &db,
        "PM-x",
        "M-1",
        "mergear",
        TS,
        Some("pr:7"),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");
    assert_eq!(
        uno(&db, "M-1").head.as_deref(),
        Some(H1),
        "opening head comes from the typed feed"
    );
    abrir(
        &db,
        "PM-x",
        "M-2",
        "mergear",
        TS,
        None,
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");
    assert_eq!(
        movimiento(&db, &uno(&db, "M-2")).expect("q"),
        Movimiento::Quieto,
        "no object"
    );

    // The PR signs, merges and closes through the live path.
    let mut d = doc("T", "T--PM-x--1", "firmado");
    d["pr"] = json!(7);
    d["pr_head"] = json!(H1);
    d["pr_repo"] = json!("owner/app");
    escribir(&mut db, tmp.path(), "T--PM-x--1", &d);
    merge_queue(&mut db, "T--PM-x--1");
    let mut d = doc("T", "T--PM-x--1", "closed");
    d["pr"] = json!(7);
    d["pr_head"] = json!(H1);
    d["pr_repo"] = json!("owner/app");
    escribir(&mut db, tmp.path(), "T--PM-x--1", &d);
    assert_eq!(
        cierre_de(&db, "M-1").as_deref(),
        Some("hecho: Mergeada (T--PM-x--1)"),
        "the merge event itself closed it"
    );
    sin_escrito(&db);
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
    abrir(
        &db,
        "PM-x",
        "M-2",
        "c",
        TS,
        Some("pr:1"),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open after migration");
    drop(db);
    let db = base(tmp.path());
    assert_eq!(
        uno(&db, "M-2").objeto.as_deref(),
        Some("pr:1"),
        "reconnect is idempotent"
    );
}

#[test]
fn an_integrated_ticket_walked_as_typed_events_ends_the_commitment() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut db = base(tmp.path());
    abrir(
        &db,
        "PM-r",
        "M-1",
        "claude",
        TS,
        Some("ticket:RUST-9"),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");
    for status in ["pending", "lanzado", "en_gate", "verified"] {
        escribir(
            &mut db,
            tmp.path(),
            "RUST-9--PM-r--1",
            &doc("RUST-9", "RUST-9--PM-r--1", status),
        );
    }
    let mut d = doc("RUST-9", "RUST-9--PM-r--1", "registrado");
    d["pr"] = json!(1);
    d["pr_head"] = json!(H1);
    d["pr_repo"] = json!("owner/app");
    escribir(&mut db, tmp.path(), "RUST-9--PM-r--1", &d);
    let mut d = doc("RUST-9", "RUST-9--PM-r--1", "firmado");
    d["pr"] = json!(1);
    d["pr_head"] = json!(H1);
    d["pr_repo"] = json!("owner/app");
    escribir(&mut db, tmp.path(), "RUST-9--PM-r--1", &d);
    merge_queue(&mut db, "RUST-9--PM-r--1");
    let mut d = doc("RUST-9", "RUST-9--PM-r--1", "closed");
    d["pr"] = json!(1);
    d["pr_head"] = json!(H1);
    d["pr_repo"] = json!("owner/app");
    escribir(&mut db, tmp.path(), "RUST-9--PM-r--1", &d);
    assert_eq!(
        cierre_de(&db, "M-1").as_deref(),
        Some("hecho: Mergeada (RUST-9--PM-r--1)"),
        "the merge event itself closed it"
    );
    sin_escrito(&db);
}

#[test]
fn ticket_progress_is_avance_and_a_payload_rewrite_is_quiet() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut db = base(tmp.path());
    abrir(
        &db,
        "PM-r",
        "M-4",
        "claude",
        TS,
        Some("ticket:RUST-9"),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");

    // A launch is progress: the watermark moves and the quiet clock restarts.
    escribir(
        &mut db,
        tmp.path(),
        "RUST-9--PM-r--1",
        &doc("RUST-9", "RUST-9--PM-r--1", "pending"),
    );
    let Movimiento::Avance(evento, nota) = movimiento(&db, &uno(&db, "M-4")).expect("q") else {
        panic!("a launch is progress");
    };
    assert_eq!(nota, "ticket RUST-9 encolado (RUST-9--PM-r--1)");
    relay_log::compromiso::avanzar(
        &db,
        &uno(&db, "M-4"),
        evento,
        "2026-12-08 19:00 +0000",
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("advance");
    assert_eq!(
        movimiento(&db, &uno(&db, "M-4")).expect("q"),
        Movimiento::Quieto
    );

    // The session starting is progress too.
    escribir(
        &mut db,
        tmp.path(),
        "RUST-9--PM-r--1",
        &doc("RUST-9", "RUST-9--PM-r--1", "lanzado"),
    );
    let Movimiento::Avance(evento, nota) = movimiento(&db, &uno(&db, "M-4")).expect("q") else {
        panic!("starting work is progress");
    };
    assert_eq!(nota, "ticket RUST-9 lanzado (RUST-9--PM-r--1)");
    relay_log::compromiso::avanzar(
        &db,
        &uno(&db, "M-4"),
        evento,
        "2026-12-08 19:00 +0000",
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("advance");

    // Another ticket stays quiet: the prefix is the ticket plus `--`.
    escribir(
        &mut db,
        tmp.path(),
        "RUST-9B--PM-r--2",
        &doc("RUST-9B", "RUST-9B--PM-r--2", "pending"),
    );
    assert_eq!(
        movimiento(&db, &uno(&db, "M-4")).expect("q"),
        Movimiento::Quieto,
        "another ticket"
    );

    // A payload-only rewrite of the same state registers nothing.
    let mut d = doc("RUST-9", "RUST-9--PM-r--1", "lanzado");
    d["reporte"] = json!("informe.md");
    escribir(&mut db, tmp.path(), "RUST-9--PM-r--1", &d);
    assert_eq!(
        movimiento(&db, &uno(&db, "M-4")).expect("q"),
        Movimiento::Quieto,
        "same state rewritten"
    );

    // The attempt dying without delivering is progress as well.
    let mut d = doc("RUST-9", "RUST-9--PM-r--1", "sin_entrega");
    d["motivo"] = json!("infra");
    escribir(&mut db, tmp.path(), "RUST-9--PM-r--1", &d);
    let Movimiento::Avance(evento, nota) = movimiento(&db, &uno(&db, "M-4")).expect("q") else {
        panic!("a dead attempt is progress");
    };
    assert_eq!(nota, "ticket RUST-9 sin_entrega (RUST-9--PM-r--1)");
    relay_log::compromiso::avanzar(
        &db,
        &uno(&db, "M-4"),
        evento,
        "2026-12-08 19:00 +0000",
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("advance");
    assert_eq!(
        movimiento(&db, &uno(&db, "M-4")).expect("q"),
        Movimiento::Quieto
    );
    assert_eq!(
        uno(&db, "M-4").progreso_ts.as_deref(),
        Some("2026-12-08 19:00 +0000"),
        "the quiet clock restarts at the progress"
    );
    sin_escrito(&db);
}

#[test]
fn one_ticket_commitment_per_holder_and_an_answer_never_closes_it() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let db = base(tmp.path());
    abrir(
        &db,
        "PM-r",
        "M-1",
        "lanzador",
        TS,
        Some("ticket:RUST-7"),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");
    abrir(
        &db,
        "PM-r",
        "M-2",
        "claude",
        TS,
        Some("ticket:RUST-7"),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("dedup");
    abrir(
        &db,
        "PM-s",
        "M-3",
        "claude",
        TS,
        Some("ticket:RUST-7"),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("other holder");
    let ids: Vec<String> = abiertos(&db)
        .expect("rows")
        .into_iter()
        .map(|e| e.id)
        .collect();
    // RE-ENCARGO-CON-OBJETO: one per-object commitment per holder (only
    // M-1 carries the object for PM-r), but the deduped message still gets
    // its own object-less row so `--re` can close that message alone.
    assert_eq!(ids, ["M-1", "M-2", "M-3"]);
    assert_eq!(uno(&db, "M-2").objeto, None);

    assert!(relay_log::compromiso::responder(
        &db,
        "PM-r",
        "M-1",
        "respuesta M-9 en x",
        TS,
        relay_log::compromiso::PLAZO_SECS
    )
    .expect("answer"));
    assert_eq!(uno(&db, "M-1").progreso_ts.as_deref(), Some(TS));

    // Answering the deduped message closes only that message row; the
    // per-object commitment (M-1) stays open until the object's outcome.
    assert!(relay_log::compromiso::responder(
        &db,
        "PM-r",
        "M-2",
        "respuesta M-10 en x",
        TS,
        relay_log::compromiso::PLAZO_SECS
    )
    .expect("answer"));
    assert_eq!(
        abiertos(&db)
            .expect("rows")
            .iter()
            .map(|e| e.id.as_str())
            .collect::<Vec<_>>(),
        ["M-1", "M-3"]
    );

    abrir(
        &db,
        "PM-r",
        "M-4",
        "claude",
        TS,
        None,
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("question");
    assert!(relay_log::compromiso::responder(
        &db,
        "PM-r",
        "M-4",
        "respuesta M-10 en x",
        TS,
        relay_log::compromiso::PLAZO_SECS
    )
    .expect("answer"));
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
    abrir(
        &db,
        "PM-r",
        "M-1",
        "gate",
        TS,
        Some("pr:3@a328bb5"),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");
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
    abrir(
        &db,
        "PM-r",
        "M-1",
        "gate",
        TS,
        Some("pr:9@h1"),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");
    assert!(matches!(
        movimiento(&db, &uno(&db, "M-1")).expect("move"),
        Movimiento::Quieto
    ));
    // The live request already registered another head: done.
    abrir(
        &db,
        "PM-r",
        "M-2",
        "gate",
        TS,
        Some("pr:9@h0"),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");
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
    abrir(
        &db,
        "PM-r",
        "M-1",
        "claude",
        TS,
        Some("ticket:RUST-9"),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");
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
    abrir(
        &db,
        "PM-r",
        "M-1",
        "tablero",
        TS,
        Some("ticket:RUST-7"),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("board");
    abrir(
        &db,
        "claude",
        "M-2",
        "PM-r",
        TS,
        Some("ticket:RUST-7"),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("question");
    abrir(
        &db,
        "claude",
        "M-3",
        "PM-s",
        TS,
        Some("ticket:RUST-8"),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("other");
    assert!(relay_log::compromiso::responder(
        &db,
        "claude",
        "M-2",
        "respuesta M-9",
        TS,
        relay_log::compromiso::PLAZO_SECS
    )
    .expect("answer"));
    assert!(relay_log::compromiso::responder(
        &db,
        "claude",
        "M-3",
        "respuesta M-10",
        TS,
        relay_log::compromiso::PLAZO_SECS
    )
    .expect("answer"));
    let ids: Vec<String> = abiertos(&db)
        .expect("rows")
        .into_iter()
        .map(|e| e.id)
        .collect();
    assert_eq!(ids, ["M-1", "M-3"]);
}

/// Register `pedido` as PR 7 at `head` through the live receipt path
/// (the walk `registrar-pr` writes).
fn registrar_pr(base: &mut Connection, raiz: &Path, pedido: &str, head: &str, repo: &str) {
    for status in ["pending", "lanzado", "en_gate", "verified"] {
        let mut d = doc("T", pedido, status);
        d["commit"] = json!(head);
        escribir(base, raiz, pedido, &d);
    }
    let mut d = doc("T", pedido, "registrado");
    d["commit"] = json!(head);
    d["pr"] = json!(7);
    d["pr_head"] = json!(head);
    d["pr_repo"] = json!(repo);
    escribir(base, raiz, pedido, &d);
}

/// ALARMA-ROJO-CIERRA: the red-merge obligation opens on
/// `pr:<repo>#7@<head A>` (as `alarma_merge_rojo` ensures it). A retry of
/// the same ticket delivering at head B — its delivery documents name no
/// PR yet, exactly like the live `entregar` — fulfils it, with no `--re`
/// and before the PR is re-registered (#1673: the retry's `Entregado` at
/// the new head left M-4967 open until `registrar-pr` named the PR).
#[test]
fn a_retry_delivery_at_a_new_head_closes_the_red_obligation() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut db = base(tmp.path());
    registrar_pr(&mut db, tmp.path(), "T--PM-x--1", H1, "owner/app");
    abrir(
        &db,
        "PM-x",
        "M-red",
        "mergear",
        TS,
        Some(&format!("pr:owner/app#7@{H1}")),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");
    assert_eq!(
        movimiento(&db, &uno(&db, "M-red")).expect("q"),
        Movimiento::Quieto,
        "no movement yet"
    );

    // The retry delivers at a new head; the delivery walk carries no PR.
    for status in ["pending", "lanzado"] {
        escribir(
            &mut db,
            tmp.path(),
            "T--PM-x--2",
            &doc("T", "T--PM-x--2", status),
        );
    }
    let mut d = doc("T", "T--PM-x--2", "en_gate");
    d["commit"] = json!(H2);
    escribir(&mut db, tmp.path(), "T--PM-x--2", &d);
    // COMPROMISO-UNO-POR-OBJETO: the delivery's own write closes it.
    assert_eq!(
        cierre_de(&db, "M-red"),
        Some(format!("pr 7 registrada en {}", &H2[..12]))
    );
    sin_escrito(&db);
}

/// ALARMA-ROJO-CIERRA: a PR that merges fulfils the red obligation on the
/// `Mergeada` typed event itself, without waiting for a later `closed`
/// receipt (#1685 stayed open in `delivered`: merged on the forge, its
/// pedido never reached a final receipt state).
#[test]
fn a_merged_pr_closes_the_red_obligation_without_a_closed_receipt() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut db = base(tmp.path());
    registrar_pr(&mut db, tmp.path(), "T--PM-x--1", H1, "owner/app");
    abrir(
        &db,
        "PM-x",
        "M-red",
        "mergear",
        TS,
        Some(&format!("pr:owner/app#7@{H1}")),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");
    assert_eq!(
        movimiento(&db, &uno(&db, "M-red")).expect("q"),
        Movimiento::Quieto,
        "no movement yet"
    );
    let mut d = doc("T", "T--PM-x--1", "firmado");
    d["commit"] = json!(H1);
    d["pr"] = json!(7);
    d["pr_head"] = json!(H1);
    d["pr_repo"] = json!("owner/app");
    escribir(&mut db, tmp.path(), "T--PM-x--1", &d);
    merge_queue(&mut db, "T--PM-x--1");
    assert_eq!(
        cierre_de(&db, "M-red").as_deref(),
        Some("hecho: Mergeada (T--PM-x--1)"),
        "the merge event itself closed it"
    );
    sin_escrito(&db);
}

/// ALARMA-ROJO-CIERRA: with no movement the red obligation stays open
/// (and escalates on the usual ladder).
#[test]
fn a_red_obligation_without_movement_stays_open() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut db = base(tmp.path());
    registrar_pr(&mut db, tmp.path(), "T--PM-x--1", H1, "owner/app");
    abrir(
        &db,
        "PM-x",
        "M-red",
        "mergear",
        TS,
        Some(&format!("pr:owner/app#7@{H1}")),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");
    assert_eq!(
        movimiento(&db, &uno(&db, "M-red")).expect("q"),
        Movimiento::Quieto
    );
    assert_eq!(abiertos(&db).expect("rows").len(), 1, "still owed");
}

/// COMPROMISO-PR-AVANCE: a relaunch of the PR's ticket within the term is
/// progress on the `pr:` commitment, not silence — even though the relaunch
/// names no PR yet (M-7065 on #2134 escalated six minutes after its dev was
/// relaunched). Another ticket's launch stays quiet.
#[test]
fn a_relaunch_of_the_pr_ticket_is_progress_on_the_pr_commitment() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut db = base(tmp.path());
    registrar_pr(&mut db, tmp.path(), "T--PM-x--1", H1, "owner/app");
    abrir(
        &db,
        "PM-x",
        "M-red",
        "mergear",
        TS,
        Some(&format!("pr:owner/app#7@{H1}")),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");

    // Another ticket moving says nothing about PR 7.
    escribir(
        &mut db,
        tmp.path(),
        "U--PM-x--1",
        &doc("U", "U--PM-x--1", "pending"),
    );
    assert_eq!(
        movimiento(&db, &uno(&db, "M-red")).expect("q"),
        Movimiento::Quieto,
        "another ticket"
    );

    // The PR's ticket is relaunched: progress, the quiet clock restarts.
    escribir(
        &mut db,
        tmp.path(),
        "T--PM-x--2",
        &doc("T", "T--PM-x--2", "pending"),
    );
    let Movimiento::Avance(evento, nota) = movimiento(&db, &uno(&db, "M-red")).expect("q") else {
        panic!("a relaunch of the PR's ticket is progress");
    };
    assert_eq!(nota, "ticket T encolado (T--PM-x--2)");
    relay_log::compromiso::avanzar(
        &db,
        &uno(&db, "M-red"),
        evento,
        "2026-12-08 19:00 +0000",
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("advance");
    assert_eq!(
        movimiento(&db, &uno(&db, "M-red")).expect("q"),
        Movimiento::Quieto,
        "no movement after the progress"
    );
    assert_eq!(
        abiertos(&db).expect("rows").len(),
        1,
        "the PR is still owed"
    );
    sin_escrito(&db);
}

/// One gate run of project `demo` with this verdict on `m::wobbly`,
/// through the live path: a `gate.finished` event like the gate writer
/// records.
fn gate_run(base: &mut Connection, tree: &str, resultado: &str, estado_test: &str) {
    relay_log::gate::registrar(
        base,
        &json!({
            "inicio": "2026-12-12T00:00:00Z",
            "proyecto": "demo",
            "tree": tree,
            "sha": tree,
            "etapa": "mergear",
            "resultado": resultado,
            "pruebas": [{"id": "m::wobbly", "seconds": 1.0, "status": estado_test, "flaky": false}],
            "fallos": [],
        }),
    )
    .expect("gate row");
}

/// COMPROMISO-SIN-SALIDA (M-18433): `gate-cola` opens a flaky-test
/// `[encargo]` with `--objeto gate-test:…`; no reply can ever close it
/// (`inbox send --to gate-cola` is refused), so the green gate verdict
/// after the watermark must.
#[test]
fn a_green_gate_verdict_ends_the_system_gate_test_commitment() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut db = base(tmp.path());
    abrir(
        &db,
        "PM-x",
        "M-1",
        "gate-cola",
        TS,
        Some("gate-test:demo:m::wobbly"),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");
    assert_eq!(
        movimiento(&db, &uno(&db, "M-1")).expect("q"),
        Movimiento::Quieto,
        "no gate word yet"
    );
    gate_run(&mut db, "tree-b", "ok", "passed");
    assert_eq!(
        movimiento(&db, &uno(&db, "M-1")).expect("q"),
        Movimiento::Hecho("test m::wobbly verde en el gate (tree-b)".to_string())
    );
    sin_escrito(&db);
}

/// A full-suite green run without per-test detail implies the test passed
/// and ends the commitment too.
#[test]
fn a_full_suite_green_run_without_test_detail_ends_it_too() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut db = base(tmp.path());
    abrir(
        &db,
        "PM-x",
        "M-1",
        "gate-cola",
        TS,
        Some("gate-test:demo:m::wobbly"),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");
    relay_log::gate::registrar(
        &mut db,
        &json!({
            "inicio": "2026-12-12T00:00:00Z",
            "proyecto": "demo",
            "tree": "tree-d",
            "sha": "tree-d",
            "etapa": "mergear",
            "resultado": "ok",
            "fallos": [],
        }),
    )
    .expect("gate row");
    assert_eq!(
        movimiento(&db, &uno(&db, "M-1")).expect("q"),
        Movimiento::Hecho("test m::wobbly verde en el gate (tree-d)".to_string())
    );
    sin_escrito(&db);
}

/// A later gate failure keeps the commitment open: only the latest
/// verdict after the watermark closes.
#[test]
fn a_later_gate_failure_keeps_the_gate_test_commitment_open() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut db = base(tmp.path());
    abrir(
        &db,
        "PM-x",
        "M-1",
        "gate-cola",
        TS,
        Some("gate-test:demo:m::wobbly"),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");
    gate_run(&mut db, "tree-b", "ok", "passed");
    gate_run(&mut db, "tree-c", "rojo", "failed");
    assert_eq!(
        movimiento(&db, &uno(&db, "M-1")).expect("q"),
        Movimiento::Quieto,
        "the latest verdict is red"
    );
    sin_escrito(&db);
}

/// A superseded request owes its PR while the relaunch is in flight, and
/// stops owing it once the relaunch chain ends (12-12: #1618 replaced by
/// #1642, merged, kept escalating to the owner).
#[test]
fn a_superseded_pr_request_ends_when_its_relaunch_chain_ends() {
    let dir = tempfile::tempdir().expect("tmp");
    let db = base(dir.path());
    fila(
        &db,
        "T--PM-r--1",
        r#"{"status":"superseded","pr":3,"pr_head":"a328bb5","superseded_by":"T--PM-r--2"}"#,
    );
    fila(
        &db,
        "T--PM-r--2",
        r#"{"status":"superseded","superseded_by":"T--PM-r--3"}"#,
    );
    fila(&db, "T--PM-r--3", r#"{"status":"delivered","pr":4}"#);
    abrir(
        &db,
        "PM-r",
        "M-1",
        "motor",
        TS,
        Some("pr:3@a328bb5"),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");
    let m = movimiento(&db, &uno(&db, "M-1")).expect("move");
    assert!(
        !matches!(m, Movimiento::Hecho(_)),
        "relaunch in flight still owes: {m:?}"
    );
    db.execute(
        "UPDATE recibos SET datos = '{\"status\":\"closed\",\"pr\":4}' WHERE id = 'T--PM-r--3'",
        [],
    )
    .expect("close");
    let m = movimiento(&db, &uno(&db, "M-1")).expect("move");
    assert!(
        matches!(m, Movimiento::Hecho(ref n) if n.contains("sin pedido vivo")),
        "{m:?}"
    );
}

/// `cierre` of the row `id`, `None` while it is open.
fn cierre_de(base: &Connection, id: &str) -> Option<String> {
    base.query_row(
        "SELECT cierre FROM compromiso WHERE id = ?1 AND cerrada_ts IS NOT NULL",
        params![id],
        |f| f.get(0),
    )
    .ok()
}

fn abrir_en(base: &Connection, para: &str, id: &str, objeto: &str) {
    abrir(
        base,
        para,
        id,
        "claude",
        TS,
        Some(objeto),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");
}

/// COMPROMISO-CIERRA-EN-TERMINAL: `Mergeada` closes, in the transaction that
/// writes it and before any pass, every open commitment on its PR — one per
/// head included (#2115 kept two, M-19805 on #2123 waited for `vence_ts`) —
/// and the one on its ticket, while other PRs and repos stay owed.
#[test]
fn the_merge_event_closes_every_commitment_on_its_pr_and_ticket_at_once() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut db = base(tmp.path());
    registrar_pr(&mut db, tmp.path(), "T--PM-x--1", H1, "owner/app");
    let mut d = doc("T", "T--PM-x--1", "firmado");
    d["commit"] = json!(H1);
    d["pr"] = json!(7);
    d["pr_head"] = json!(H1);
    d["pr_repo"] = json!("owner/app");
    escribir(&mut db, tmp.path(), "T--PM-x--1", &d);
    // Opened after the signature at H1: a signature registering H1 would
    // otherwise already close the row owed at H2 (COMPROMISO-UNO-POR-OBJETO).
    abrir_en(&db, "PM-x", "M-legacy", &format!("pr:7@{H1}"));
    abrir_en(&db, "PM-x", "M-h1", &format!("pr:owner/app#7@{H1}"));
    abrir_en(&db, "PM-y", "M-h2", &format!("pr:owner/app#7@{H2}"));
    abrir_en(&db, "PM-x", "M-ticket", "ticket:T");
    abrir_en(&db, "PM-x", "M-otra", &format!("pr:owner/app#70@{H1}"));
    abrir_en(&db, "PM-x", "M-repo", &format!("pr:other/app#7@{H1}"));
    abrir_en(&db, "PM-x", "M-ocho", &format!("pr:8@{H1}"));
    for id in ["M-legacy", "M-h1", "M-h2", "M-ticket"] {
        assert!(cierre_de(&db, id).is_none(), "{id} open before the merge");
    }
    merge_queue(&mut db, "T--PM-x--1");
    for id in ["M-legacy", "M-h1", "M-h2", "M-ticket"] {
        assert_eq!(
            cierre_de(&db, id).as_deref(),
            Some("hecho: Mergeada (T--PM-x--1)"),
            "{id} closed by the merge itself"
        );
    }
    for id in ["M-otra", "M-repo", "M-ocho"] {
        assert!(
            cierre_de(&db, id).is_none(),
            "{id} is another PR: untouched"
        );
    }
}

/// COMPROMISO-CIERRA-EN-TERMINAL: `Descartado` ends the request's PR in
/// the same act, while the ticket commitment stays open: a discard is
/// progress, the ticket gets relaunched (owner 2026-12-12).
#[test]
fn the_discard_event_closes_the_pr_but_keeps_the_ticket_commitment() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut db = base(tmp.path());
    registrar_pr(&mut db, tmp.path(), "T--PM-x--1", H1, "owner/app");
    abrir_en(&db, "PM-x", "M-pr", &format!("pr:owner/app#7@{H1}"));
    abrir_en(&db, "PM-x", "M-t", "ticket:T");
    abrir_en(&db, "PM-x", "M-otra", &format!("pr:owner/app#8@{H1}"));
    emitir(
        &mut db,
        relay_core::evento::Evento::Descartado {
            pedido: PedidoId::nuevo("T--PM-x--1").expect("id"),
            motivo: "dropped".to_string(),
            actor: relay_core::evento::Actor::nuevo("test").expect("actor"),
            en: relay_core::evento::Instante::nuevo("2026-12-12T00:00:00Z").expect("instant"),
        },
        "d-0",
    );
    assert_eq!(
        cierre_de(&db, "M-pr").as_deref(),
        Some("hecho: Descartado (T--PM-x--1)"),
        "the discarded request's PR dies with it"
    );
    assert!(
        cierre_de(&db, "M-t").is_none(),
        "a discard is progress on the ticket, not its end"
    );
    assert!(cierre_de(&db, "M-otra").is_none(), "another PR: untouched");
}

/// CIERRE-UNICO: `revisar … devuelve` over a head ends the commitment owed
/// on `pr:N@<head>` in the same transaction (#2217: it stayed open, escalated
/// to the owner and blocked the stop hook), while the ticket commitment and
/// another PR's stay owed — the rework opens its own on registration.
#[test]
fn the_return_event_closes_the_heads_pr_commitment_but_not_the_ticket() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut db = base(tmp.path());
    registrar_pr(&mut db, tmp.path(), "T--PM-x--1", H1, "owner/app");
    abrir_en(&db, "PM-x", "M-pr", &format!("pr:owner/app#7@{H1}"));
    abrir_en(&db, "PM-x", "M-t", "ticket:T");
    abrir_en(&db, "PM-x", "M-otra", &format!("pr:owner/app#8@{H1}"));
    emitir(
        &mut db,
        relay_core::evento::Evento::Devuelto {
            pedido: PedidoId::nuevo("T--PM-x--1").expect("id"),
            motivo: "devuelve".to_string(),
            actor: relay_core::evento::Actor::nuevo("test").expect("actor"),
            en: relay_core::evento::Instante::nuevo("2026-12-21T00:00:00Z").expect("instant"),
            cause: Some(relay_core::evento::ReturnCause::Review),
        },
        "d-1",
    );
    assert_eq!(
        cierre_de(&db, "M-pr").as_deref(),
        Some("hecho: Devuelto (T--PM-x--1)"),
        "the returned head's commitment ends with the return"
    );
    assert!(cierre_de(&db, "M-t").is_none(), "the ticket is still owed");
    assert!(cierre_de(&db, "M-otra").is_none(), "another PR: untouched");
}

/// CIERRE-UNICO: a relaunched rework (`Reintentado`) superseding the head
/// ends a commitment still owed on that head the same way (the backstop for
/// an obligation opened after the return, e.g. by a late escalation drain).
#[test]
fn the_retry_event_closes_the_superseded_heads_pr_commitment() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut db = base(tmp.path());
    registrar_pr(&mut db, tmp.path(), "T--PM-x--1", H1, "owner/app");
    emitir(
        &mut db,
        relay_core::evento::Evento::Devuelto {
            pedido: PedidoId::nuevo("T--PM-x--1").expect("id"),
            motivo: "devuelve".to_string(),
            actor: relay_core::evento::Actor::nuevo("test").expect("actor"),
            en: relay_core::evento::Instante::nuevo("2026-12-21T00:00:00Z").expect("instant"),
            cause: Some(relay_core::evento::ReturnCause::Review),
        },
        "d-1",
    );
    abrir_en(&db, "PM-x", "M-pr", &format!("pr:owner/app#7@{H1}"));
    abrir_en(&db, "PM-x", "M-t", "ticket:T");
    emitir(
        &mut db,
        relay_core::evento::Evento::Reintentado {
            pedido: PedidoId::nuevo("T--PM-x--1").expect("id"),
            intento: relay_core::ids::IntentoId::nuevo("I-2".to_string()).expect("intento"),
            base: relay_core::ids::Sha::nuevo(H2.to_string()).expect("base"),
            actor: relay_core::evento::Actor::nuevo("test").expect("actor"),
            en: relay_core::evento::Instante::nuevo("2026-12-21T00:01:00Z").expect("instant"),
        },
        "r-1",
    );
    assert_eq!(
        cierre_de(&db, "M-pr").as_deref(),
        Some("hecho: Reintentado (T--PM-x--1)"),
        "the superseded head's commitment ends with the new attempt"
    );
    assert!(cierre_de(&db, "M-t").is_none(), "the ticket is still owed");
}

/// COMPROMISO-UNO-POR-OBJETO: registering the PR at a new head closes the
/// commitments owed at the old head inside the registering transaction —
/// no pass, no `movimiento` — while the row at the new head and another
/// repo's row stay owed (#2152, #2154: ~17 rows waited for `vence_ts`).
#[test]
fn registering_a_new_head_closes_the_old_head_commitment_in_the_same_write() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut db = base(tmp.path());
    registrar_pr(&mut db, tmp.path(), "T--PM-x--1", H1, "owner/app");
    abrir_en(&db, "PM-x", "M-h1", &format!("pr:owner/app#7@{H1}"));
    abrir_en(&db, "po", "M-legacy", "pr:7");
    abrir_en(&db, "PM-y", "M-h2", &format!("pr:owner/app#7@{H2}"));
    abrir_en(&db, "PM-x", "M-repo", &format!("pr:other/app#7@{H1}"));
    // The same request registers the PR again at H2 (a pushed rework).
    let mut d = doc("T", "T--PM-x--1", "registrado");
    d["commit"] = json!(H2);
    d["pr"] = json!(7);
    d["pr_head"] = json!(H2);
    d["pr_repo"] = json!("owner/app");
    escribir(&mut db, tmp.path(), "T--PM-x--1", &d);
    let cierre = format!("pr 7 registrada en {}", &H2[..12]);
    for id in ["M-h1", "M-legacy"] {
        assert_eq!(
            cierre_de(&db, id).as_deref(),
            Some(cierre.as_str()),
            "{id} closed by the registration itself"
        );
    }
    assert!(cierre_de(&db, "M-h2").is_none(), "owed at the new head");
    assert!(
        cierre_de(&db, "M-repo").is_none(),
        "another repo: untouched"
    );
}

/// ESTADO-ESCALADO: the escalation queues one effect for the `po` role (never
/// a mailbox literal) and the supervisor's approval closes the commitment on
/// `pedido:<id>` in the same act. Every new fact is parsed from JSON, so on a
/// tree without it the test fails by assertion, not by a missing import.
#[test]
fn the_escalation_owes_the_order_to_the_po_and_the_approval_closes_it() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut db = base(tmp.path());
    for status in ["pending", "lanzado", "en_gate", "verified"] {
        escribir(&mut db, tmp.path(), "P-ESC", &doc("ESC-1", "P-ESC", status));
    }
    let mut d = doc("ESC-1", "P-ESC", "registrado");
    d["pr"] = json!(7);
    d["pr_head"] = json!(H1);
    escribir(&mut db, tmp.path(), "P-ESC", &d);

    // The PO owes the order from the moment it is parked.
    abrir(
        &db,
        "PO",
        "M-esc",
        "motor",
        TS,
        Some("pedido:P-ESC"),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");

    let escalado: Option<relay_core::evento::Evento> = serde_json::from_value(json!({
        "Escalated": {
            "pedido": "P-ESC",
            "class": "reviewers_disagree",
            "detail": "lentes en desacuerdo",
            "actor": "motor",
            "en": "2026-12-19T12:00:00Z",
        }
    }))
    .ok();
    assert_eq!(
        escalado.as_ref().map(relay_core::evento::Evento::nombre),
        Some("Escalated")
    );
    let Some(escalado) = escalado else { return };
    relay_log::registrar(&mut db, &escalado, "t-escalado", None).expect("escalado");

    let destino: String = db
        .query_row(
            "SELECT destinatario FROM outbox WHERE clave LIKE 'P-ESC:escalar:%'",
            [],
            |f| f.get(0),
        )
        .expect("the escalation leaves one outbox row");
    assert_eq!(destino, "po", "the role, never a mailbox literal");

    let aprobado: Option<relay_core::evento::Evento> = serde_json::from_value(json!({
        "Approved": {
            "pedido": "P-ESC",
            "head": H1,
            "source": "supervisor",
            "actor": "supervisor",
            "en": "2026-12-19T12:01:00Z",
        }
    }))
    .ok();
    assert_eq!(
        aprobado.as_ref().map(relay_core::evento::Evento::nombre),
        Some("Approved")
    );
    let Some(aprobado) = aprobado else { return };
    relay_log::registrar(&mut db, &aprobado, "t-resolve", None).expect("approved");
    assert!(
        abiertos(&db)
            .expect("rows")
            .iter()
            .all(|e| e.objeto.as_deref() != Some("pedido:P-ESC")),
        "the supervisor's act closes what the escalation owed"
    );
}

/// PASADA-CUENTA-REAL: the earliest due commitment names its object, so a
/// `vencimiento` pass line can say which term woke it; nothing due names
/// nothing.
#[test]
fn vencido_objeto_names_the_earliest_due_commitment() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let db = base(tmp.path());
    assert_eq!(
        relay_log::compromiso::vencido_objeto(&db, 2_000_000_000).expect("query"),
        None,
        "nothing open, nothing due"
    );
    abrir(
        &db,
        "po",
        "msg-lejano",
        "motor",
        "2026-01-01T00:00:00Z",
        Some("ticket:LEJANO"),
        3600,
    )
    .expect("open far");
    abrir(
        &db,
        "po",
        "msg-temprano",
        "motor",
        "2026-01-01T00:00:00Z",
        Some("ticket:TEMPRANO"),
        60,
    )
    .expect("open early");
    let ahora = relay_log::compromiso::vencido_objeto(&db, i64::MAX)
        .expect("query")
        .expect("due instant")
        .0
        + 120;
    assert_eq!(
        relay_log::compromiso::vencido_objeto(&db, ahora).expect("query"),
        Some((ahora - 120, "ticket:TEMPRANO".to_string())),
        "the earliest due term names the object"
    );
}
