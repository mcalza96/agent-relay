//! Idempotent outbox: the only source of `M-NNN` IDs (RUST-30).
//!
//! A SQLite `AUTOINCREMENT` table gives distinct, increasing IDs even with
//! four concurrent writers: `busy_timeout` makes them take turns and the
//! `UNIQUE` key turns a resend into a no-op. The `.md` writer is `Mailbox`,
//! which takes the file lock before reserving an ID.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension};

use crate::Error;

/// Key de dedup: `(ticket, event, recipient)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key {
    pub ticket: String,
    pub event: String,
    pub recipient: String,
}

impl Key {
    /// Canonical text, with a separator absent from ticket IDs.
    #[must_use]
    pub fn text(&self) -> String {
        format!(
            "{}\u{1f}{}\u{1f}{}",
            self.ticket, self.event, self.recipient
        )
    }
}

/// Result of reserving an ID: `is_new == false` means an idempotent resend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reservation {
    pub id: i64,
    pub is_new: bool,
}

/// One outbox per mailbox: `<root>/.relay/<pm>.avisos.db`.
///
/// Python numbers messages per mailbox, so a shared sequence would give `M-2`
/// to the first message of a second mailbox. A file per `pm` keeps the
/// AUTOINCREMENT and the dedup key while reproducing that numbering.
pub struct Outbox {
    db: Connection,
}

impl Outbox {
    /// Opens (or creates) the outbox in WAL mode.
    ///
    /// Fail-closed: `root` must look like an inbox
    /// (`relay_core::inbox::not_inbox_reason`); otherwise no directory and
    /// no database file is created and the error names the root.
    pub fn open(root: &Path, pm: &str) -> Result<Self, Error> {
        if let Some(reason) = relay_core::inbox::not_inbox_reason(root) {
            return Err(Error::NotInbox {
                path: root.display().to_string(),
                reason,
            });
        }
        let path: PathBuf = root.join(".relay").join(format!("{pm}.avisos.db"));
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Error::Io {
                path: parent.display().to_string(),
                reason: e.to_string(),
            })?;
        }
        let db = Connection::open(&path)?;
        db.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA busy_timeout=5000;
             CREATE TABLE IF NOT EXISTS outbox(
               id INTEGER PRIMARY KEY AUTOINCREMENT,
               key TEXT NOT NULL UNIQUE,
               ticket TEXT NOT NULL,
               event TEXT NOT NULL,
               recipient TEXT NOT NULL
             );",
        )?;
        Ok(Self { db })
    }

    /// Raise the AUTOINCREMENT counter so the next ID exceeds `minimum`.
    ///
    /// Needed when the mailbox already had rows (or an archived file) and the
    /// outbox is new: an ID must not repeat an existing row's ID.
    pub fn ensure_min(&self, minimum: i64) -> Result<(), Error> {
        self.db.execute(
            "INSERT INTO sqlite_sequence(name, seq)
             SELECT 'outbox', ?1 WHERE NOT EXISTS
               (SELECT 1 FROM sqlite_sequence WHERE name='outbox');",
            [minimum],
        )?;
        self.db.execute(
            "UPDATE sqlite_sequence SET seq = MAX(seq, ?1) WHERE name='outbox';",
            [minimum],
        )?;
        Ok(())
    }

    /// Reserve the ID of a send. A resend with the same key returns the original
    /// ID with `is_new = false`; the caller then writes no new row.
    pub fn reserve(&self, key: &Key) -> Result<Reservation, Error> {
        let text = key.text();
        let changed = self.db.execute(
            "INSERT OR IGNORE INTO outbox(key, ticket, event, recipient)
             VALUES (?1, ?2, ?3, ?4);",
            rusqlite::params![text, key.ticket, key.event, key.recipient],
        )?;
        if changed == 1 {
            return Ok(Reservation {
                id: self.db.last_insert_rowid(),
                is_new: true,
            });
        }
        let id = self
            .db
            .query_row("SELECT id FROM outbox WHERE key=?1;", [&text], |row| {
                row.get::<_, i64>(0)
            })
            .optional()?
            .ok_or_else(|| Error::MissingId(key.text()))?;
        Ok(Reservation { id, is_new: false })
    }
}
