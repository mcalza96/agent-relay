//! Inbox root shape: what counts as an inbox and how a gestion resolves to it.
//!
//! The event database lives under exactly one root per gestion,
//! `<gestion>/inbox`, and every outbox next to it. Stray databases appear when
//! a caller passes the project checkout or the gestion instead: SQLite then
//! silently creates a second, empty database and the state splits in two.
//! This module is the single definition of the shape (no twins): a
//! fail-closed predicate plus gestion-to-inbox resolution.

use std::path::{Path, PathBuf};

/// Child directory holding the mailboxes of a gestion.
pub const INBOX_DIR: &str = "inbox";

/// Why `root` is not an inbox root (`None` means it passes).
///
/// Fail-closed on the two shapes that produced the measured strays: a git
/// checkout is never an inbox, and a gestion root (with an `inbox/` child)
/// is never the inbox itself. Anything else passes: mailbox markers cannot
/// be required at open time, because provisioning starts from nothing (an
/// empty directory, a first send racing `archivo/`, reopening a live
/// database) and real inboxes hold tool files no list can close over.
#[must_use]
pub fn not_inbox_reason(root: &Path) -> Option<String> {
    if root.join(".git").exists() {
        return Some(format!(
            "{} is a git checkout, not an inbox root",
            root.display()
        ));
    }
    if root.join(INBOX_DIR).is_dir() {
        return Some(format!(
            "{} is a gestion root (it holds inbox/); use {}",
            root.display(),
            root.join(INBOX_DIR).display()
        ));
    }
    None
}

/// Whether `root` passes [`not_inbox_reason`].
#[must_use]
pub fn is_inbox_root(root: &Path) -> bool {
    not_inbox_reason(root).is_none()
}

/// Gestion roots resolve to their inbox; anything else is returned as is.
///
/// A gestion root holds the mailboxes one level down (`<gestion>/inbox`);
/// an inbox root itself never resolves further, even in the pathological
/// case of holding an `inbox/` child of its own.
#[must_use]
pub fn resolve_inbox(root: &Path) -> PathBuf {
    if root.join(INBOX_DIR).is_dir() && !is_inbox_root(root) {
        root.join(INBOX_DIR)
    } else {
        root.to_path_buf()
    }
}
