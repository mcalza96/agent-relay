//! Single-writer mailboxes: idempotent sends and monotonic IDs (RUST-30).
//!
//! `relay-notify` is the only writer of `inbox/*.md` in this phase. It keeps
//! the format read by JS plugins and harnesses; structurally, the `M-NNN` ID
//! comes from the single `eventos.db` outbox (FUENTE-UNICA-S7) and the
//! `(ticket, event, recipient)` key makes a resend idempotent.
#![forbid(unsafe_code)]

pub mod format;
pub mod mailbox;
pub(crate) mod semilla;
pub mod sin_registro;

pub use format::Message;
pub use mailbox::{check, mailboxes, number, AckEstado, Key, Mailbox, SendRequest, SendResult};

/// Library errors (`anyhow` only lives in `relay-cli`).
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// I/O error while reading or writing a mailbox.
    #[error("I/O at {path}: {reason}")]
    Io { path: String, reason: String },
    /// SQLite (opening, ID reservation).
    #[error("outbox: {0}")]
    Sql(#[from] rusqlite::Error),
    /// Event-log failure (mailbox facts live in `eventos.db` since FUENTE-UNICA-S3).
    #[error("log: {0}")]
    Log(#[from] relay_log::Error),
    /// Could not take the mailbox exclusive lock.
    #[error("lock: {0}")]
    Lock(String),
    /// Invalid mailbox name.
    #[error("invalid mailbox: {0}")]
    InvalidMailbox(String),
    /// Invalid sender name.
    #[error("invalid sender: {0}")]
    Sender(String),
    /// Empty message.
    #[error("empty message")]
    Empty,
    /// Missing allowed initial label.
    #[error("message must start with an allowed label")]
    Label,
    /// A hand-sent `[listo]`: only `dev_worktree entregar` on accept emits it.
    #[error("[listo] is emitted by `dev_worktree entregar` on accept; devs never send it by hand")]
    ManualListo,
    /// Date that follows neither `FMT` nor RFC 3339.
    #[error("unreadable date: {0}")]
    Date(String),
    /// The owning root is not an inbox root: nothing was created.
    #[error("not an inbox root: {path}: {reason}")]
    NotInbox { path: String, reason: String },
}
