//! Mailbox facts (FUENTE-UNICA-S3): sends, acks, notes and archive moves are
//! `mensaje.*` events; the fold renders live and archived rows from them.
//!
//! Written before any reader moved: the shape pinned here is what the
//! `<buzon>.md` view regenerates from after the cut.

#![allow(clippy::expect_used)]

use relay_log::buzon;

fn mundo() -> (tempfile::TempDir, rusqlite::Connection) {
    let dir = tempfile::tempdir().expect("tempdir");
    let inbox = dir.path().join("inbox");
    std::fs::create_dir_all(&inbox).expect("inbox");
    let ruta = relay_log::ruta_db(&inbox);
    let base = relay_log::conectar(&ruta).expect("db connects");
    (dir, base)
}

#[test]
fn a_sent_message_folds_back_verbatim() {
    let (_dir, base) = mundo();
    assert!(buzon::record_sent(
        &base,
        "PM-x",
        "M-1",
        "dev-A",
        "[encargo] haz",
        "2026-12-08 10:00 +0000",
        0
    )
    .expect("record"));
    let rows = buzon::live(&base, "PM-x").expect("fold");
    assert_eq!(rows.len(), 1);
    let r = &rows[0];
    assert_eq!(r.id, "M-1");
    assert_eq!(r.sender, "dev-A");
    assert_eq!(r.text, "[encargo] haz");
    assert_eq!(r.sent, "2026-12-08 10:00 +0000");
    assert_eq!(r.read, None);
    assert_eq!(r.archived_month, None);
    // The fact carries no ticket/pr keys: the generated columns stay null.
    let (ticket, pr): (Option<String>, Option<i64>) = base
        .query_row(
            "SELECT ticket, pr FROM eventos WHERE tipo = 'mensaje.enviado'",
            [],
            |f| Ok((f.get(0).unwrap_or(None), f.get(1).unwrap_or(None))),
        )
        .expect("generated columns");
    assert_eq!(ticket.as_deref(), Some("buzon:PM-x"));
    assert_eq!(pr, None);
}

/// A non-JSON fact row stays `Error::Json`.
#[test]
fn invalid_json_fact_row_is_json_error() {
    let (_dir, base) = mundo();
    assert!(buzon::record_sent(
        &base,
        "PM-x",
        "M-1",
        "dev-A",
        "uno",
        "2026-12-08 10:00 +0000",
        0
    )
    .expect("record"));
    // `1e999`: accepted by SQLite's generated columns, rejected by `serde_json`.
    base.execute(
        "INSERT INTO eventos(pedido, tipo, datos, actor, ts, origen)
         VALUES('buzon:PM-x', 'mensaje.enviado', '{\"id\":\"M-3\",\"sender\":\"dev-A\",\"text\":1e999,\"sent\":\"2026-12-08 11:00 +0000\"}', 'dev-A', '2026-12-08 11:00 +0000', 'broken:1')",
        [],
    )
    .expect("seed broken row");
    assert!(
        matches!(
            buzon::live(&base, "PM-x"),
            Err(relay_log::Error::Json { .. })
        ),
        "invalid JSON row must stay Error::Json"
    );
}

#[test]
fn resend_with_same_key_records_nothing() {
    let (_dir, base) = mundo();
    assert!(buzon::record_sent(
        &base,
        "PM-x",
        "M-1",
        "dev-A",
        "[aviso] a",
        "2026-12-08 10:00 +0000",
        0
    )
    .expect("first"));
    assert!(!buzon::record_sent(
        &base,
        "PM-x",
        "M-1",
        "dev-A",
        "[aviso] a",
        "2026-12-08 10:00 +0000",
        0
    )
    .expect("resend"));
    assert_eq!(buzon::live(&base, "PM-x").expect("fold").len(), 1);
}

#[test]
fn legacy_duplicate_ids_keep_both_rows() {
    let (_dir, base) = mundo();
    assert!(buzon::record_sent(
        &base,
        "PM-x",
        "M-1",
        "dev-A",
        "[encargo] a",
        "2026-12-08 10:00 +0000",
        0
    )
    .expect("first"));
    assert!(buzon::record_sent(
        &base,
        "PM-x",
        "M-1",
        "dev-B",
        "[aviso] b",
        "2026-12-08 10:00 +0000",
        1
    )
    .expect("duplicate"));
    let rows = buzon::live(&base, "PM-x").expect("fold");
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|r| r.id == "M-1"));
}

#[test]
fn first_ack_wins_and_marks_every_same_id_row() {
    let (_dir, base) = mundo();
    buzon::record_sent(
        &base,
        "PM-x",
        "M-1",
        "dev-A",
        "[encargo] a",
        "2026-12-08 10:00 +0000",
        0,
    )
    .expect("sent");
    buzon::record_sent(
        &base,
        "PM-x",
        "M-1",
        "dev-B",
        "[aviso] b",
        "2026-12-08 10:00 +0000",
        1,
    )
    .expect("duplicate");
    assert!(buzon::record_ack(
        &base,
        "PM-x",
        "M-1",
        "2026-12-08 10:00 +0000",
        "2026-12-08 11:00 +0000",
        "PM-x"
    )
    .expect("ack"));
    // A second ack of the same generation from another actor changes nothing.
    assert!(!buzon::record_ack(
        &base,
        "PM-x",
        "M-1",
        "2026-12-08 10:00 +0000",
        "2026-12-08 12:00 +0000",
        "otro"
    )
    .expect("re-ack"));
    let rows = buzon::live(&base, "PM-x").expect("fold");
    assert_eq!(rows.len(), 2);
    for r in &rows {
        let mark = r.read.as_ref().expect("read");
        assert_eq!(mark.when, "2026-12-08 11:00 +0000");
        assert_eq!(mark.by, "PM-x");
    }
}

#[test]
fn an_old_generation_ack_never_swallows_the_live_row_ack() {
    let (_dir, base) = mundo();
    // Old generation, acked and archived (portafolio PO M-187..M-196).
    buzon::record_sent(
        &base,
        "PO",
        "M-187",
        "Director-entrega",
        "[bloqueo] viejo",
        "2026-11-03 14:56 -0300",
        0,
    )
    .expect("old sent");
    buzon::record_ack(
        &base,
        "PO",
        "M-187",
        "2026-11-03 14:56 -0300",
        "2026-11-03 15:00 -0300",
        "PO",
    )
    .expect("old ack");
    buzon::record_archived(
        &base,
        "PO",
        "M-187",
        "2026-11-03 14:56 -0300",
        "2026-11",
        "sistema",
        "2026-11-03 15:01 -0300",
    )
    .expect("archive");
    // New generation with the same id, live and unread.
    buzon::record_sent(
        &base,
        "PO",
        "M-187",
        "PM-nucleo",
        "[encargo] nuevo",
        "2026-11-04 10:16 -0300",
        1,
    )
    .expect("new sent");
    // The new ack carries its own key: it is not swallowed by the old one.
    assert!(buzon::record_ack(
        &base,
        "PO",
        "M-187",
        "2026-11-04 10:16 -0300",
        "2026-12-14 10:00 +0000",
        "PO"
    )
    .expect("new ack"));
    let live = buzon::live(&base, "PO").expect("live");
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].id, "M-187");
    assert_eq!(live[0].text, "[encargo] nuevo");
    assert!(live[0].read.is_some(), "the live row is read now");
}

#[test]
fn last_note_wins_for_the_text() {
    let (_dir, base) = mundo();
    buzon::record_sent(
        &base,
        "PM-x",
        "M-1",
        "dev-A",
        "[aviso] a",
        "2026-12-08 10:00 +0000",
        0,
    )
    .expect("sent");
    buzon::record_noted(
        &base,
        "PM-x",
        "M-1",
        "[aviso] a · b {clase:x}",
        "s",
        "2026-12-08 10:01 +0000",
    )
    .expect("first note");
    buzon::record_noted(
        &base,
        "PM-x",
        "M-1",
        "[aviso] a · b {clase:x} · c {clase:y}",
        "s",
        "2026-12-08 10:02 +0000",
    )
    .expect("second note");
    // The same text twice is a no-op.
    assert!(!buzon::record_noted(
        &base,
        "PM-x",
        "M-1",
        "[aviso] a · b {clase:x} · c {clase:y}",
        "s",
        "2026-12-08 10:03 +0000"
    )
    .expect("repeat"));
    let rows = buzon::live(&base, "PM-x").expect("fold");
    assert_eq!(rows[0].text, "[aviso] a · b {clase:x} · c {clase:y}");
}

#[test]
fn archived_rows_leave_the_live_fold() {
    let (_dir, base) = mundo();
    buzon::record_sent(
        &base,
        "PM-x",
        "M-1",
        "dev-A",
        "[aviso] a",
        "2026-11-04 10:00 +0000",
        0,
    )
    .expect("sent 1");
    buzon::record_ack(
        &base,
        "PM-x",
        "M-1",
        "2026-11-04 10:00 +0000",
        "2026-11-04 11:00 +0000",
        "PM-x",
    )
    .expect("ack 1");
    buzon::record_sent(
        &base,
        "PM-x",
        "M-2",
        "dev-B",
        "[aviso] b",
        "2026-12-08 10:00 +0000",
        0,
    )
    .expect("sent 2");
    assert!(buzon::record_archived(
        &base,
        "PM-x",
        "M-1",
        "2026-11-04 10:00 +0000",
        "2026-11",
        "s",
        "2026-12-09 10:00 +0000"
    )
    .expect("archive"));
    // Archiving twice is a no-op.
    assert!(!buzon::record_archived(
        &base,
        "PM-x",
        "M-1",
        "2026-11-04 10:00 +0000",
        "2026-11",
        "s",
        "2026-12-09 10:00 +0000"
    )
    .expect("re-archive"));
    let live = buzon::live(&base, "PM-x").expect("live");
    assert_eq!(
        live.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
        vec!["M-2"]
    );
    let old = buzon::archived(&base, "PM-x").expect("archived");
    assert_eq!(old.len(), 1);
    assert_eq!(old[0].id, "M-1");
    assert_eq!(old[0].archived_month.as_deref(), Some("2026-11"));
    let all = buzon::all(&base, "PM-x").expect("all");
    assert_eq!(all.len(), 2);
}

#[test]
fn rows_come_back_in_numeric_id_order() {
    let (_dir, base) = mundo();
    for (id, text) in [("M-2", "b"), ("M-10", "j"), ("M-1", "a")] {
        buzon::record_sent(
            &base,
            "PM-x",
            id,
            "dev-A",
            text,
            "2026-12-08 10:00 +0000",
            0,
        )
        .expect("sent");
    }
    let ids: Vec<String> = buzon::live(&base, "PM-x")
        .expect("fold")
        .into_iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(ids, vec!["M-1", "M-2", "M-10"]);
}

#[test]
fn mailboxes_lists_fact_holders_and_max_id_covers_archived() {
    let (_dir, base) = mundo();
    assert!(buzon::mailboxes(&base).expect("empty").is_empty());
    buzon::record_sent(
        &base,
        "PM-b",
        "M-1",
        "dev-A",
        "[aviso] a",
        "2026-12-08 10:00 +0000",
        0,
    )
    .expect("sent b");
    buzon::record_sent(
        &base,
        "PM-a",
        "M-7",
        "dev-A",
        "[aviso] a",
        "2026-12-08 10:00 +0000",
        0,
    )
    .expect("sent a");
    assert_eq!(
        buzon::mailboxes(&base).expect("mailboxes"),
        vec!["PM-a".to_string(), "PM-b".to_string()]
    );
    assert_eq!(buzon::max_id(&base, "PM-a").expect("max"), 7);
    buzon::record_archived(
        &base,
        "PM-a",
        "M-7",
        "2026-12-08 10:00 +0000",
        "2026-12",
        "s",
        "2026-12-09 10:00 +0000",
    )
    .expect("archive");
    assert_eq!(buzon::max_id(&base, "PM-a").expect("max archived"), 7);
    assert_eq!(buzon::max_id(&base, "PM-nobody").expect("max empty"), 0);
}

#[test]
fn an_absent_mailbox_folds_empty() {
    let (_dir, base) = mundo();
    assert!(buzon::live(&base, "PM-nobody").expect("live").is_empty());
    assert!(buzon::all(&base, "PM-nobody").expect("all").is_empty());
    assert!(!buzon::seeded(&base, "PM-nobody").expect("seeded"));
    buzon::record_sent(
        &base,
        "PM-x",
        "M-1",
        "dev-A",
        "[aviso] a",
        "2026-12-08 10:00 +0000",
        0,
    )
    .expect("sent");
    assert!(buzon::seeded(&base, "PM-x").expect("seeded now"));
}

/// A database whose first fact is a message still auto-imports the
/// legacy receipts before the first `registrar` (cut regression lock:
/// `auto_importar` must not count `mensaje.*` facts).
#[test]
fn a_buzon_first_database_still_auto_imports_legacy_receipts() {
    use relay_core::evento::{Actor, Evento, Instante};
    use relay_core::ids::{IntentoId, PedidoId, SesionId};
    let tmp = tempfile::tempdir().expect("tempdir");
    let gestion = tmp.path().join("gestion");
    let inbox = gestion.join("inbox");
    std::fs::create_dir_all(inbox.join(".lanzar")).expect("lanzar");
    std::fs::create_dir_all(gestion.join(".sesiones")).expect("sesiones");
    std::fs::write(
        inbox.join(".lanzar/FIX-ENCOLADO.delivery"),
        r#"{"base": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "branch": "dev/FIX-ENCOLADO", "created": "2026-12-01T00:00:00Z", "id": "FIX-ENCOLADO", "status": "encolado", "ticket": "FIX-ENCOLADO"}"#,
    )
    .expect("receipt");
    // The mailbox writes first: the database is born holding only messages.
    let ruta = relay_log::ruta_db(&inbox);
    let base = relay_log::conectar(&ruta).expect("db connects");
    buzon::record_sent(
        &base,
        "PM-x",
        "M-1",
        "dev-A",
        "[aviso] a",
        "2026-12-08 10:00 +0000",
        0,
    )
    .expect("sent");
    drop(base);
    let mut base = relay_log::conectar(&ruta).expect("db reconnects");
    let evento = Evento::Arrancado {
        pedido: PedidoId::nuevo("FIX-ENCOLADO".to_string()).expect("id"),
        intento: IntentoId::nuevo("I-1".to_string()).expect("intento"),
        sesion: SesionId::nuevo("ses-test".to_string()).expect("sesion"),
        actor: Actor::nuevo("test").expect("actor"),
        en: Instante::nuevo("2026-12-02T00:00:00Z").expect("instante"),
    };
    relay_log::registrar(&mut base, &evento, "origen-nuevo", None)
        .expect("the legacy receipt imports before the first real event");
}

#[test]
fn next_number_comes_from_the_counter_not_from_walking_events() {
    let (_dir, base) = mundo();
    buzon::record_sent(
        &base,
        "PM-c",
        "M-7",
        "dev-A",
        "[aviso] a",
        "2026-12-16 10:00 +0000",
        0,
    )
    .expect("history");
    // First reserve seeds the counter once from the history: 7 + 1.
    let (first, fresh) = buzon::reservar(&base, "PM-c", "k-1").expect("first");
    assert_eq!((first.as_str(), fresh), ("M-8", true));
    // A sent event written behind the counter's back is not walked: the
    // counter is the single source of the next number.
    buzon::record_sent(
        &base,
        "PM-c",
        "M-40",
        "dev-A",
        "[aviso] b",
        "2026-12-16 10:01 +0000",
        0,
    )
    .expect("foreign");
    let (second, _) = buzon::reservar(&base, "PM-c", "k-2").expect("second");
    assert_eq!(second, "M-9");
    // The same key still returns its recorded id without moving the counter.
    let (again, fresh) = buzon::reservar(&base, "PM-c", "k-2").expect("again");
    assert_eq!((again.as_str(), fresh), ("M-9", false));
    let (third, _) = buzon::reservar(&base, "PM-c", "k-3").expect("third");
    assert_eq!(third, "M-10");
}
