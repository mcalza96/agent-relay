//! Harness mirror seed for the live-panel busy/idle test.
//!
//! Lives outside `panel_live.rs` so the `single_writer` architecture test
//! does not see a raw open next to the store markers. This helper only
//! touches the throwaway harness mirror passed in, never the event log.

#![forbid(unsafe_code)]

use std::path::Path;

/// Seeds `db_path` with one busy `session_v2` row carrying `title` and
/// hands back the open handle so the test can flip the row to idle with
/// `execute` (no second open at the call site).
///
/// # Panics
///
/// Panics on I/O or SQL errors: test-only helper.
pub(crate) fn seed_busy_session(db_path: &Path, title: &str) -> rusqlite::Connection {
    let db = rusqlite::Connection::open(db_path).expect("db");
    db.execute_batch(
        "CREATE TABLE session_v2 (id TEXT PRIMARY KEY, parent_id TEXT, title TEXT, \
         directory TEXT, time_archived INTEGER, time_busy INTEGER, time_idle INTEGER);",
    )
    .expect("seed");
    db.execute(
        "INSERT INTO session_v2 (id, title, time_busy, time_idle) VALUES ('ses_t9', ?1, 30, 20)",
        [title],
    )
    .expect("seed");
    db
}
