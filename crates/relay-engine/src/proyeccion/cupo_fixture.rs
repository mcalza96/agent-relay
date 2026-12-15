//! Harness mirror seed for the quota busy/idle test.
//!
//! Lives outside `cupo.rs` so the `single_writer` architecture test
//! does not see a raw open next to the store markers. This helper only
//! touches the throwaway harness mirror passed in, never the event log.

#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use std::path::Path;

/// Seeds `db_path` with one busy `session_v2` row for `id`/`title`.
/// The handle is closed before returning: the test reads the mirror
/// back through the harness port.
///
/// # Panics
///
/// Panics on I/O or SQL errors: test-only helper.
pub(crate) fn seed_busy_session(db_path: &Path, id: &str, title: &str) {
    let db = rusqlite::Connection::open(db_path).expect("db");
    db.execute_batch(
        "CREATE TABLE session_v2(id TEXT PRIMARY KEY, parent_id TEXT, title TEXT, \
         time_archived INTEGER, time_busy INTEGER, time_idle INTEGER, model TEXT)",
    )
    .expect("seed");
    db.execute(
        "INSERT INTO session_v2(id, title, time_archived, time_busy, time_idle) \
         VALUES(?1, ?2, NULL, 2, 1)",
        [id, title],
    )
    .expect("seed");
}
