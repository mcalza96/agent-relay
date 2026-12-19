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
use serde_json::Value;

use crate::Error;

/// Adds the agent-token column to an existing store. Additive and
/// idempotent, run on every connect like `compromiso::migrar`: a store at the
/// current schema version still gains the column without a version bump, and
/// older binaries ignore it.
pub(crate) fn migrar(base: &Connection) -> Result<(), Error> {
    let tiene: i64 = base.query_row(
        "SELECT COUNT(*) FROM pragma_table_info('sesiones') WHERE name = 'token'",
        [],
        |fila| fila.get(0),
    )?;
    if tiene == 0 {
        base.execute_batch("ALTER TABLE sesiones ADD COLUMN token TEXT;")?;
    }
    Ok(())
}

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

/// Binds the agent token to one session row (IDENTIDAD-AGENTE): the token
/// survives `/clear`, the provider id is the attribute.
pub fn vincular_token(
    base: &Connection,
    sesion: &str,
    rol: &str,
    token: &str,
) -> Result<(), Error> {
    let token = token.trim();
    if token.is_empty() {
        return Ok(());
    }
    base.execute(
        "UPDATE sesiones SET token = ?1 WHERE sesion = ?2 AND rol = ?3",
        params![token, sesion, rol.trim().to_lowercase()],
    )?;
    Ok(())
}

/// [`vincular_token`] for every row of the session (the hook knows the
/// provider id and the token, not the role). A row already carrying another
/// token is never overwritten: the provider id is an attribute, not the
/// identity (IDENTIDAD-AGENTE), so a foreign token cannot adopt it by id.
pub fn vincular_token_sesion(base: &Connection, sesion: &str, token: &str) -> Result<(), Error> {
    let token = token.trim();
    if token.is_empty() {
        return Ok(());
    }
    base.execute(
        "UPDATE sesiones SET token = ?1 WHERE sesion = ?2 AND (token IS NULL OR token = ?1)",
        params![token, sesion],
    )?;
    Ok(())
}

/// Every row carrying `token`, oldest first: the provider-id lineage of one
/// agent when the harness opened a row per conversation.
pub fn por_token(base: &Connection, token: &str) -> Result<Vec<Value>, Error> {
    let mut consulta = base.prepare(
        "SELECT sesion, rol, buzon, harness FROM sesiones
         WHERE token = ?1 ORDER BY rowid",
    )?;
    let filas = consulta.query_map([token.trim()], |fila| {
        Ok(serde_json::json!({
            "sesion": fila.get::<_, String>(0)?,
            "rol": fila.get::<_, String>(1)?,
            "buzon": fila.get::<_, Option<String>>(2)?,
            "harness": fila.get::<_, Option<String>>(3)?,
        }))
    })?;
    filas.collect::<Result<Vec<_>, _>>().map_err(Error::Sql)
}
