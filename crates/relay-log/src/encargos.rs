//! EVENTOS-T1e: an `[encargo]` to a PM is an open obligation until answered.
//!
//! The mailbox ack only says a message was read; it never closes an
//! `[encargo]` (owner 2026-12-08). A row opens when `relay inbox send`
//! delivers an `[encargo]` to a PM mailbox and closes only on a recorded fact:
//! a message from that PM with `--re M-NNN` (or an event on its object, in a
//! later slice). `relay avisos pasar` reminds and escalates the open rows
//! (`relay_avisos::encargos`). No text is parsed beyond the label the sender
//! command already validates.

use rusqlite::{params, Connection, OptionalExtension};

use crate::Error;

/// One open `[encargo]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Encargo {
    /// Mailbox that owes the answer (`PM-rust`).
    pub para: String,
    /// Message id in that mailbox (`M-1296`).
    pub id: String,
    /// Who sent it (`claude`).
    pub de: String,
    /// Opening instant, as the mailbox stamps it.
    pub abierta_ts: String,
}

/// Open the obligation for a delivered `[encargo]`; a resend is a no-op.
pub fn abrir(base: &Connection, para: &str, id: &str, de: &str, ts: &str) -> Result<(), Error> {
    base.execute(
        "INSERT OR IGNORE INTO encargos(para, id, de, abierta_ts) VALUES (?1, ?2, ?3, ?4)",
        params![para, id, de, ts],
    )?;
    Ok(())
}

/// Whether `id` is an open `[encargo]` owed by `quien`.
pub fn abierto(base: &Connection, quien: &str, id: &str) -> Result<bool, Error> {
    let fila: Option<i64> = base
        .query_row(
            "SELECT 1 FROM encargos WHERE para = ?1 AND id = ?2 AND cerrada_ts IS NULL",
            params![quien, id],
            |f| f.get(0),
        )
        .optional()?;
    Ok(fila.is_some())
}

/// Close `id` owed by `quien` with the answer `cierre` (e.g. `respuesta M-2720
/// en claude`). Returns false when nothing open matched.
pub fn cerrar(
    base: &Connection,
    quien: &str,
    id: &str,
    cierre: &str,
    ts: &str,
) -> Result<bool, Error> {
    let n = base.execute(
        "UPDATE encargos SET cerrada_ts = ?3, cierre = ?4
         WHERE para = ?1 AND id = ?2 AND cerrada_ts IS NULL",
        params![quien, id, ts, cierre],
    )?;
    Ok(n > 0)
}

/// Every open `[encargo]`, oldest first.
pub fn abiertos(base: &Connection) -> Result<Vec<Encargo>, Error> {
    let mut stmt = base.prepare(
        "SELECT para, id, de, abierta_ts FROM encargos
         WHERE cerrada_ts IS NULL ORDER BY abierta_ts, para, id",
    )?;
    let filas = stmt.query_map([], |f| {
        Ok(Encargo {
            para: f.get(0)?,
            id: f.get(1)?,
            de: f.get(2)?,
            abierta_ts: f.get(3)?,
        })
    })?;
    Ok(filas.collect::<Result<Vec<_>, _>>()?)
}
