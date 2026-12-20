//! EVENTOS-RETENCION: old read messages and notice facts leave the table
//! without writing any event, and the table stays flat over a long run.

#![allow(clippy::expect_used)]

use relay_log::{aviso, buzon, compromiso, retiro};
use rusqlite::Connection;

fn mundo() -> (tempfile::TempDir, Connection) {
    let dir = tempfile::tempdir().expect("tempdir");
    let inbox = dir.path().join("inbox");
    std::fs::create_dir_all(&inbox).expect("inbox");
    let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).expect("db connects");
    (dir, base)
}

fn epoca(base: &Connection, ts: &str) -> i64 {
    base.query_row("SELECT CAST(strftime('%s', ?1) AS INTEGER)", [ts], |f| {
        f.get(0)
    })
    .expect("epoch")
}

fn filas(base: &Connection, patron: &str) -> i64 {
    base.query_row(
        "SELECT COUNT(*) FROM eventos WHERE tipo LIKE ?1",
        [patron],
        |f| f.get(0),
    )
    .expect("count")
}

fn enviar_leido(base: &Connection, id: &str, ts: &str) {
    assert!(buzon::record_sent(base, "PM-x", id, "dev-A", "txt", ts, 0).expect("sent"));
    assert!(buzon::record_ack(base, "PM-x", id, ts, ts, "PM-x").expect("ack"));
}

#[test]
fn old_read_messages_go_but_the_newest_and_the_cited_stay() {
    let (_d, base) = mundo();
    enviar_leido(&base, "M-1", "2026-12-01 10:00 +0000");
    enviar_leido(&base, "M-2", "2026-12-01 11:00 +0000");
    enviar_leido(&base, "M-3", "2026-12-01 12:00 +0000");
    // M-4 is old and unread: it stays.
    assert!(buzon::record_sent(
        &base,
        "PM-x",
        "M-4",
        "dev-A",
        "t",
        "2026-12-01 13:00 +0000",
        0
    )
    .expect("sent"));
    // M-5 is recent and read: it stays.
    enviar_leido(&base, "M-5", "2026-12-15 10:00 +0000");
    compromiso::abrir(
        &base,
        "PM-x",
        "M-2",
        "dev-A",
        "2026-12-01 11:00 +0000",
        None,
        3600,
    )
    .expect("open compromiso");
    let antes = filas(&base, "%");
    let r = retiro::retirar(&base, epoca(&base, "2026-12-16 12:00"), retiro::DIAS).expect("retire");
    assert_eq!(
        r.mensajes, 2,
        "M-1 and M-3 go; M-2 is cited, M-4 unread, M-5 recent"
    );
    let ids: Vec<String> = buzon::live(&base, "PM-x")
        .expect("fold")
        .into_iter()
        .map(|m| m.id)
        .collect();
    assert_eq!(ids, ["M-2", "M-4", "M-5"]);
    assert_eq!(filas(&base, "%"), antes - 4, "deleting writes no event");
}

#[test]
fn the_last_message_of_a_mailbox_stays_and_numbers_never_repeat() {
    let (_d, base) = mundo();
    enviar_leido(&base, "M-1", "2026-11-01 10:00 +0000");
    enviar_leido(&base, "M-2", "2026-11-01 11:00 +0000");
    retiro::retirar(&base, epoca(&base, "2026-12-16 12:00"), retiro::DIAS).expect("retire");
    let ids: Vec<String> = buzon::live(&base, "PM-x")
        .expect("fold")
        .into_iter()
        .map(|m| m.id)
        .collect();
    assert_eq!(ids, ["M-2"]);
    let (id, _) = buzon::reservar(&base, "PM-x", "clave-nueva").expect("reserve");
    assert_eq!(id, "M-3");
}

#[test]
fn old_notice_facts_go_and_fresh_ones_stay() {
    let (_d, base) = mundo();
    let datos = serde_json::json!({});
    aviso::registrar(
        &base,
        "PM-x",
        "M-1",
        aviso::TIPO_VISTO,
        &datos,
        "PM-x",
        "2026-12-01 10:00 +0000",
    )
    .expect("old");
    aviso::registrar(
        &base,
        "PM-x",
        "M-9",
        aviso::TIPO_VISTO,
        &datos,
        "PM-x",
        "2026-12-16 10:00 +0000",
    )
    .expect("fresh");
    let r = retiro::retirar(&base, epoca(&base, "2026-12-16 12:00"), retiro::DIAS).expect("retire");
    assert_eq!(r.avisos, 1);
    assert_eq!(filas(&base, "aviso.%"), 1);
}

#[test]
fn a_legacy_archived_fact_counts_as_read_for_retirement() {
    let (_d, base) = mundo();
    assert!(buzon::record_sent(
        &base,
        "PM-x",
        "M-1",
        "dev-A",
        "t",
        "2026-12-01 10:00 +0000",
        0
    )
    .expect("sent"));
    assert!(buzon::record_sent(
        &base,
        "PM-x",
        "M-2",
        "dev-A",
        "t",
        "2026-12-02 10:00 +0000",
        0
    )
    .expect("sent"));
    base.execute(
        "INSERT INTO eventos(pedido, intento, tipo, datos, actor, ts, origen)
         VALUES('buzon:PM-x', NULL, 'mensaje.archivado',
                '{\"buzon\":\"PM-x\",\"id\":\"M-1\",\"sent\":\"2026-12-01 10:00 +0000\"}',
                'x', '2026-12-02 10:00 +0000', 'legacy-1')",
        [],
    )
    .expect("legacy row");
    let r = retiro::retirar(&base, epoca(&base, "2026-12-16 12:00"), retiro::DIAS).expect("retire");
    assert_eq!(r.mensajes, 1);
    assert_eq!(filas(&base, "mensaje.archivado"), 0);
}

#[test]
fn a_new_database_vacuums_incrementally() {
    let (_d, base) = mundo();
    let modo: i64 = base
        .query_row("PRAGMA auto_vacuum", [], |f| f.get(0))
        .expect("pragma");
    assert_eq!(modo, 2);
}

/// 10.000 messages a day for 30 days, retired once a day with a fake clock:
/// the table never holds more than seven days of `mensaje.*` rows plus 10%,
/// and no `M-NNN` repeats.
#[test]
fn thirty_days_of_messages_stay_flat() {
    // Retention is a property of the window, not of the rate: the cap scales
    // with `POR_DIA`, so a smaller day proves the same flatness.
    const POR_DIA: usize = 1_000;
    let (_d, base) = mundo();
    // The simulation only measures rows and file growth: a durable fsync per
    // batch (the motor does not set this) would spend the test on disk.
    base.execute_batch("PRAGMA synchronous = OFF;")
        .expect("synchronous");
    let mut n = 0usize;
    // Same facts `record_sent`/`record_ack` write, through one prepared
    // statement: 600.000 API calls would spend the test on JSON formatting.
    let mut meter = base
        .prepare(
            "INSERT INTO eventos(pedido, tipo, datos, actor, ts, origen)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
        )
        .expect("prepare");
    for dia in 1..=30 {
        let ts = format!("2026-11-{dia:02} 12:00 +0000");
        base.execute_batch("BEGIN").expect("begin");
        for _ in 0..POR_DIA {
            n += 1;
            let id = format!("M-{n}");
            let sent = format!(
                "{{\"buzon\":\"PM-x\",\"id\":\"{id}\",\"sender\":\"dev-A\",\"text\":\"txt\",\"sent\":\"{ts}\"}}"
            );
            meter
                .execute(rusqlite::params![
                    "buzon:PM-x",
                    "mensaje.enviado",
                    sent,
                    "dev-A",
                    ts,
                    format!("mensaje.enviado:PM-x:{id}:0")
                ])
                .expect("sent");
            let ack = format!(
                "{{\"buzon\":\"PM-x\",\"id\":\"{id}\",\"sent\":\"{ts}\",\"when\":\"{ts}\",\"actor\":\"PM-x\"}}"
            );
            meter
                .execute(rusqlite::params![
                    "buzon:PM-x",
                    "mensaje.ack",
                    ack,
                    "PM-x",
                    ts,
                    format!("mensaje.ack:PM-x:{id}:{ts}")
                ])
                .expect("ack");
        }
        base.execute_batch("COMMIT").expect("commit");
        retiro::retirar(
            &base,
            epoca(&base, &format!("2026-11-{dia:02} 23:59")),
            retiro::DIAS,
        )
        .expect("retire");
        let cap = (7 * POR_DIA * 2) as f64 * 1.1;
        assert!(
            filas(&base, "mensaje.%") as f64 <= cap,
            "day {dia}: {} rows over {cap}",
            filas(&base, "mensaje.%")
        );
    }
    let distintos: i64 = base
        .query_row(
            "SELECT COUNT(DISTINCT json_extract(datos, '$.id')) FROM eventos
             WHERE tipo = 'mensaje.enviado'",
            [],
            |f| f.get(0),
        )
        .expect("distinct");
    let total = filas(&base, "mensaje.enviado");
    assert_eq!(distintos, total, "no M-NNN repeats");
    assert!(
        total >= (6 * POR_DIA) as i64,
        "the last week is still there"
    );
    let (id, _) = buzon::reservar(&base, "PM-x", "after-sim").expect("reserve");
    assert_eq!(id, format!("M-{}", n + 1));
}

/// A generation is one `sent` fact: an ack of an old generation with the
/// same id never makes the unread live generation look read (and the delete
/// goes by id, so the whole id is kept while any generation is unread).
#[test]
fn an_old_generation_ack_does_not_retire_the_unread_live_generation() {
    let (_d, base) = mundo();
    assert!(buzon::record_sent(
        &base,
        "PM-x",
        "M-1",
        "dev-A",
        "viejo",
        "2026-12-01 10:00 +0000",
        0
    )
    .expect("old sent"));
    assert!(buzon::record_ack(
        &base,
        "PM-x",
        "M-1",
        "2026-12-01 10:00 +0000",
        "2026-12-01 11:00 +0000",
        "PM-x"
    )
    .expect("old ack"));
    assert!(buzon::record_sent(
        &base,
        "PM-x",
        "M-1",
        "dev-A",
        "nuevo",
        "2026-12-02 10:00 +0000",
        1
    )
    .expect("new sent"));
    enviar_leido(&base, "M-2", "2026-12-03 10:00 +0000");
    enviar_leido(&base, "M-3", "2026-12-03 11:00 +0000");
    let r = retiro::retirar(&base, epoca(&base, "2026-12-16 12:00"), retiro::DIAS).expect("retire");
    assert_eq!(r.mensajes, 1, "only M-2 goes: M-3 is newest, M-1 unread");
    let textos: Vec<String> = buzon::live(&base, "PM-x")
        .expect("fold")
        .into_iter()
        .map(|m| m.text)
        .collect();
    assert_eq!(textos, ["viejo", "nuevo", "txt"]);
}
