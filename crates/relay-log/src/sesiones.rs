//! Session registry as event-store rows (FUENTE-UNICA-S6): one row per
//! launched session, upserted by `(sesion, rol)`, in the `sesiones` table
//! of `eventos.db`.
//!
//! This replaces `lanzador/registrar.rs::registrar_sesion` (the
//! `.sesiones/registro.jsonl` rewrite on every launch). Like the `gate`
//! facts, the row never passes through the request state machine and never
//! touches a projection: `registrar` never sees it. This module is the
//! only writer; readers go through [`crate::consultas::sesiones`]; the
//! legacy file is backfilled once by [`crate::importar`].

use rusqlite::{params, Connection};

use crate::Error;

/// Records the session `sesion` launched for `rol`, replacing any previous
/// row for the same pair (the registry keeps the latest launch per role).
/// `buzon` is `None` for dev launches, like the legacy file row. A mailbox
/// session holds one identity: registering it with a mailbox retires its
/// rows under other roles, so the mailbox resolver answers the current one.
pub fn registrar(
    base: &Connection,
    rol: &str,
    hash: &str,
    buzon: Option<&str>,
    harness: &str,
    sesion: &str,
    ts: &str,
) -> Result<(), Error> {
    if buzon.is_some() {
        base.execute(
            "DELETE FROM sesiones WHERE sesion = ?1 AND rol <> ?2",
            params![sesion, rol.trim().to_lowercase()],
        )?;
    }
    base.execute(
        "INSERT INTO sesiones(sesion, rol, hash, buzon, harness, ts)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(sesion, rol) DO UPDATE SET
           hash = excluded.hash, buzon = excluded.buzon,
           harness = excluded.harness, ts = excluded.ts",
        params![sesion, rol.trim().to_lowercase(), hash, buzon, harness, ts],
    )?;
    Ok(())
}
