//! Fixture for the native token sampler test: one harness row.
//!
//! Lives outside `despertar.rs` so the `single_writer` architecture test
//! does not see a raw open next to the store markers. This helper only
//! touches the throwaway harness mirror passed in, never the event log.

#![forbid(unsafe_code)]

use std::path::Path;

/// Seeds `db_path` with a single `session_v2` row (`ses_1`: 10/20/30).
///
/// # Panics
///
/// Panics on I/O or SQL errors: test-only helper.
pub(crate) fn sembrar_opencode(db_path: &Path) {
    let db = rusqlite::Connection::open(db_path).expect("db");
    db.execute_batch(
        "CREATE TABLE session_v2 (id TEXT PRIMARY KEY, parent_id TEXT, time_archived INTEGER, \
         tokens_input INTEGER, tokens_cache_read INTEGER, tokens_output INTEGER, \
         tokens_reasoning INTEGER); \
         INSERT INTO session_v2 VALUES ('ses_1', NULL, NULL, 10, 20, 30, 40);",
    )
    .expect("semilla");
}

/// Seeds `db_path` with one idle, unarchived `session_v2` row (`id`): the
/// shape a delivered dev leaves in the store, read as `inactiva` rather
/// than wakeable by itself.
///
/// # Panics
///
/// Panics on I/O or SQL errors: test-only helper.
pub(crate) fn sembrar_sesion_ociosa(db_path: &Path, id: &str) {
    let db = rusqlite::Connection::open(db_path).expect("db");
    db.execute_batch(
        "CREATE TABLE session_v2 (id TEXT PRIMARY KEY, time_archived INTEGER, \
         time_busy INTEGER, time_idle INTEGER, title TEXT);",
    )
    .expect("semilla");
    db.execute(
        "INSERT INTO session_v2 VALUES (?1, NULL, 1, 2, 'dev')",
        [id],
    )
    .expect("semilla");
}
