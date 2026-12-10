//! Reads of the receipt base for FUENTE-UNICA R3.
//!
//! The event base (`relay-log`) is the source of truth; the `.lanzar` files
//! stay as the fallback until R4 cuts them. Every reader here opens the base
//! only when its file already exists: readers never create the base, and
//! without one they behave exactly as before.

#![forbid(unsafe_code)]

use std::path::Path;

/// The open event base of `root` (an inbox root), or `None` when there is no
/// base file yet or it cannot be opened. Never creates anything.
#[must_use]
pub fn abrir(root: &Path) -> Option<rusqlite::Connection> {
    let ruta = relay_log::ruta_db(root);
    if !ruta.is_file() {
        return None;
    }
    relay_log::conectar(&ruta).ok()
}
