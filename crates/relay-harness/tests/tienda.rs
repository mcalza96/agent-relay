//! The opencode store reads: liveness and live listing (RUST-91B R3).
//!
//! Reproduces the parity snapshot captured against the deleted
//! `adapters/opencode/wake.py` store readers (`_store_sesion_estado`,
//! `_store_sesion_muerta`, `_store_sesiones`) over a fixture store in a
//! tempdir: free reads `inactiva`, busy reads `ocupada`, archived or
//! missing rows read `muerta`, an unreadable store reads fail-closed
//! (`None`, `false`, empty), and the live listing carries exactly
//! `{id, directorio, titulo}` of the unarchived rows.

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
fn el_estado_lee_muerta_ocupada_e_inactiva() {
    let (_dir, tienda) = tienda();
    assert_eq!(tienda::estado_texto(&tienda, "ses-libre"), Some("inactiva"));
    assert_eq!(
        tienda::estado_texto(&tienda, "ses-ocupada"),
        Some("ocupada")
    );
    assert_eq!(
        tienda::estado_texto(&tienda, "ses-archivada"),
        Some("muerta")
    );
    assert_eq!(
        tienda::estado_texto(&tienda, "ses-fantasma"),
        Some("muerta")
    );
    assert_eq!(tienda::estado_texto(&tienda, "ses-nula"), Some("inactiva"));
    assert!(tienda::muerta(&tienda, "ses-archivada"));
    assert!(tienda::muerta(&tienda, "ses-fantasma"));
    assert!(!tienda::muerta(&tienda, "ses-libre"));
}

#[test]
fn lo_ilegible_es_fail_closed() {
    let tienda = Opencode::en("/no-existe/opencode.db");
    assert_eq!(tienda::estado_texto(&tienda, "ses-libre"), None);
    assert!(!tienda::muerta(&tienda, "ses-libre"));
    assert!(tienda::vivas(&tienda).is_empty());
}

#[test]
fn las_vivas_traen_solo_lo_no_archivado() {
    let (_dir, tienda) = tienda();
    let mut vivas = tienda::vivas(&tienda);
    vivas.sort_by(|a, b| a.id.cmp(&b.id));
    assert_eq!(
        vivas.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(),
        vec!["ses-libre", "ses-nula", "ses-ocupada"]
    );
    let libre = vivas.iter().find(|v| v.id == "ses-libre").unwrap();
    assert_eq!(libre.directorio, "/repo/a");
    assert_eq!(libre.titulo, "PM-A");
}

#[test]
fn otro_harness_no_se_juzga() {
    assert!(tienda::propia(""));
    assert!(tienda::propia("opencode"));
    assert!(!tienda::propia("codex"));
}
