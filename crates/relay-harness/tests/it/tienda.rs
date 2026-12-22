//! The opencode store reads: ownership and the unarchived listing
//! (RUST-91B R3).
//!
//! Reproduces the parity snapshot captured against the deleted
//! `adapters/opencode/wake.py` store reader `_store_sesiones` over a fixture
//! store in a tempdir: an unreadable store answers fail-closed (empty), and
//! the listing carries exactly `{id, directorio, titulo}` of the unarchived
//! rows. Liveness is not this module's question: `reacciones::viveza_de`
//! owns it.

#![allow(clippy::unwrap_used, clippy::expect_used)]
use relay_harness::sesion::Opencode;
use relay_harness::tienda;
use rusqlite::Connection;

/// Fixture store: one free, one busy, one archived, one with NULL marks.
fn tienda() -> (tempfile::TempDir, Opencode) {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("opencode.db");
    let c = Connection::open(&db).unwrap();
    c.execute_batch(
        "create table session_v2 (id text primary key, parent_id text, title text, \
          directory text, time_archived integer, time_busy integer, time_idle integer, \
          time_created integer, time_updated integer);",
    )
    .unwrap();
    for (sid, dir, titulo, archivada, busy, idle) in [
        ("ses-libre", "/repo/a", "PM-A", None, Some(10), Some(20)),
        (
            "ses-ocupada",
            "/repo/b",
            "dev T-1",
            None,
            Some(30),
            Some(20),
        ),
        (
            "ses-archivada",
            "/repo/c",
            "PM-V",
            Some(1234),
            Some(0),
            Some(0),
        ),
        ("ses-nula", "", "", None, None, None),
    ] {
        let archivada: Option<i64> = archivada;
        let busy: Option<i64> = busy;
        let idle: Option<i64> = idle;
        c.execute(
            "insert into session_v2 (id, directory, title, time_archived, time_busy, time_idle) \
             values (?1, ?2, ?3, ?4, ?5, ?6)",
            rusqlite::params![sid, dir, titulo, archivada, busy, idle],
        )
        .unwrap();
    }
    (dir, Opencode::en(&db))
}

#[test]
fn lo_ilegible_es_fail_closed() {
    let tienda = Opencode::en("/no-existe/opencode.db");
    assert!(tienda::no_archivadas(&tienda).is_empty());
}

#[test]
fn las_no_archivadas_traen_solo_lo_no_archivado() {
    let (_dir, tienda) = tienda();
    let mut no_archivadas = tienda::no_archivadas(&tienda);
    no_archivadas.sort_by(|a, b| a.id.cmp(&b.id));
    assert_eq!(
        no_archivadas
            .iter()
            .map(|v| v.id.as_str())
            .collect::<Vec<_>>(),
        vec!["ses-libre", "ses-nula", "ses-ocupada"]
    );
    let libre = no_archivadas.iter().find(|v| v.id == "ses-libre").unwrap();
    assert_eq!(libre.directorio, "/repo/a");
    assert_eq!(libre.titulo, "PM-A");
}

#[test]
fn otro_harness_no_se_juzga() {
    assert!(tienda::propia(""));
    assert!(tienda::propia("opencode"));
    assert!(!tienda::propia("codex"));
}
