//! Opencode store reads: whether the store owns a harness, and the
//! unarchived session listing.
//!
//! Ports the store half of the deleted `adapters/opencode/wake.py`
//! (`_store_sesiones`; parity in the R3 report): the store is owned by the
//! adapter, the core never spells its path. Every read opens the base
//! read-only; an unreadable store answers fail-closed (empty), exactly like
//! the Python it replaces. Liveness is not decided here: it is
//! [`relay_engine::reacciones::viveza_de`]'s answer, and this listing only
//! names the rows that may still be asked about.
//!
//! Out of scope on purpose: the orphan refinement of [`Opencode::estado`]
//! (a dev session still marked busy with no live `opencode run` carrying
//! its title reads [`Estado::Inactiva`]) has no Python equivalent — the
//! deleted `_store_sesion_estado` read the stored mark as-is. It only fires
//! for dev titles, which neither consumer (`_muerta`, live listing) decides
//! on, and it stays because the rest of the binary already relies on it.

#![forbid(unsafe_code)]

use crate::sesion::Opencode;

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
/// One unarchived session, as [`no_archivadas`] lists it:
/// `{id, directorio, titulo}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoArchivada {
    /// Store id of the session.
    pub id: String,
    /// Working directory the session runs in (empty when unknown).
    pub directorio: String,
    /// Title of the session (empty when unknown).
    pub titulo: String,
}

/// Unarchived sessions of `tienda`, oldest first; empty when unreadable.
///
/// Mirrors `_store_sesiones`: only rows with `time_archived is null` count,
/// rows without id never occur (the column is the primary key). Being in
/// this list is not being alive (DEV-SIN-REVIVIR): liveness is
/// [`relay_engine::reacciones::viveza_de`]'s answer, asked per row by the
/// callers that need it.
#[must_use]
pub fn no_archivadas(tienda: &Opencode) -> Vec<NoArchivada> {
    let Ok(db) = crate::sesion::abrir_lectura(tienda.ruta()) else {
        return Vec::new();
    };
    let Ok(mut q) =
        db.prepare("select id, directory, title from session_v2 where time_archived is null")
    else {
        return Vec::new();
    };
    q.query_map([], |f| {
        Ok(NoArchivada {
            id: f.get::<_, String>(0)?,
            directorio: f.get::<_, Option<String>>(1)?.unwrap_or_default(),
            titulo: f.get::<_, Option<String>>(2)?.unwrap_or_default(),
        })
    })
    .map(|filas| filas.flatten().collect())
    .unwrap_or_default()
}
