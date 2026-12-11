//! Opencode store reads: liveness of one session, list of live sessions.
//!
//! Ports the store half of the deleted `adapters/opencode/wake.py`
//! (`_store_sesion_estado`, `_store_sesion_muerta`, `_store_sesiones`;
//! parity in the R3 report): the store is owned by the adapter, the core
//! never spells its path. Every read opens the base read-only; an
//! unreadable store answers fail-closed (`None`, `false`, empty), exactly
//! like the Python it replaces.
//!
//! Out of scope on purpose: the orphan refinement of [`Opencode::estado`]
//! (a dev session still marked busy with no live `opencode run` carrying
//! its title reads [`Estado::Inactiva`]) has no Python equivalent — the
//! deleted `_store_sesion_estado` read the stored mark as-is. It only fires
//! for dev titles, which neither consumer (`_muerta`, live listing) decides
//! on, and it stays because the rest of the binary already relies on it.

#![forbid(unsafe_code)]

use rusqlite::{Connection, OpenFlags};

use crate::sesion::{Estado, ObservarSesion, Opencode};

/// The only harness this store belongs to: `session_v2` is opencode's own
/// base. Rows of another harness are never judged here (the deleted Python
/// raised `LookupError` for them, which every caller read as fail-closed).
pub const HARNESS: &str = "opencode";

/// Whether `tienda` owns `harness` rows: empty (absent) means owned,
/// like a call site that already scoped to this store.
#[must_use]
pub fn propia(harness: &str) -> bool {
    harness.is_empty() || harness == HARNESS
}
/// One live session (`time_archived is null`), as the deleted
/// `_store_sesiones` answered it: `{id, directorio, titulo}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Viva {
    /// Store id of the session.
    pub id: String,
    /// Working directory the session runs in (empty when unknown).
    pub directorio: String,
    /// Title of the session (empty when unknown).
    pub titulo: String,
}

/// Live sessions of `tienda`, oldest first; empty when unreadable.
///
/// Mirrors `_store_sesiones`: only rows with `time_archived is null` count,
/// rows without id never occur (the column is the primary key).
#[must_use]
pub fn vivas(tienda: &Opencode) -> Vec<Viva> {
    let Ok(db) = Connection::open_with_flags(tienda.ruta(), OpenFlags::SQLITE_OPEN_READ_ONLY)
    else {
        return Vec::new();
    };
    let Ok(mut q) =
        db.prepare("select id, directory, title from session_v2 where time_archived is null")
    else {
        return Vec::new();
    };
    q.query_map([], |f| {
        Ok(Viva {
            id: f.get::<_, String>(0)?,
            directorio: f.get::<_, Option<String>>(1)?.unwrap_or_default(),
            titulo: f.get::<_, Option<String>>(2)?.unwrap_or_default(),
        })
    })
    .map(|filas| filas.flatten().collect())
    .unwrap_or_default()
}

/// Liveness of `sesion` in the adapter vocabulary (`ocupada`, `inactiva`,
/// `muerta`); `None` when the store cannot answer.
///
/// Mirrors `_store_sesion_estado`: a missing or archived row reads `muerta`,
/// a running turn reads `ocupada`, anything else reads `inactiva`, and an
/// unreadable store reads `None` (the caller stays fail-closed).
#[must_use]
pub fn estado_texto(tienda: &Opencode, sesion: &str) -> Option<&'static str> {
    match tienda.estado(sesion) {
        Ok(Estado::Muerta) => Some("muerta"),
        Ok(Estado::Ocupada) => Some("ocupada"),
        Ok(Estado::Inactiva) => Some("inactiva"),
        Err(_) => None,
    }
}

/// Whether `sesion` reads as archived or missing; alive or unreadable is
/// not dead. Mirrors `_store_sesion_muerta`.
#[must_use]
pub fn muerta(tienda: &Opencode, sesion: &str) -> bool {
    estado_texto(tienda, sesion) == Some("muerta")
}
