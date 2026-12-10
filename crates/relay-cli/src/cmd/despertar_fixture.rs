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
