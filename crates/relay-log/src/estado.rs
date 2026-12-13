//! Residual per-gestion state as event-store rows (FUENTE-UNICA-S9): one
//! row per key in the `estado_residual` table of `eventos.db`.
//!
//! This replaces the rewritten JSON state files that lingered under
//! `.sesiones/` after S5–S8 (the away window, the macOS sleep cache and
//! the token-sample baseline): the table is the only source of truth for
//! new writes, readers go through [`leer`] (which answers from the table
//! and falls back to the frozen legacy file only while the table has no
//! row), and no production writer touches those files any more. Like the
//! `lineas` and `sesiones` facts, the row never passes through the
//! request state machine. This module is the only writer.

use std::path::Path;

use rusqlite::{params, Connection};

use crate::Error;

/// Opens the event database of `root` (a gestion or an inbox root) only
/// when the file already exists; readers never create it.
#[must_use]
pub fn connection_for(root: &Path) -> Option<Connection> {
    let inbox = relay_core::inbox::resolve_inbox(root);
    crate::connect_if_present(&crate::ruta_db(&inbox))
}

/// The state payload stored under `clave`, or `None` when the database
/// or the row is absent (callers may then fall back to the frozen legacy
/// file, which the first [`guardar`] supersedes).
#[must_use]
pub fn leer(root: &Path, clave: &str) -> Option<String> {
    let base = connection_for(root)?;
    base.query_row(
        "SELECT datos FROM estado_residual WHERE clave = ?1",
        [clave],
        |fila| fila.get(0),
    )
    .ok()
}

/// Records the state payload `datos` (JSON text) under `clave`, replacing
/// any previous row for the same key.
pub fn guardar(root: &Path, clave: &str, datos: &str) -> Result<(), Error> {
    let inbox = relay_core::inbox::resolve_inbox(root);
    let base = crate::conectar(&crate::ruta_db(&inbox))?;
    registrar(&base, clave, datos, &relay_core::tiempo::ahora_iso())
}

/// Upserts one state row on an open connection.
pub fn registrar(base: &Connection, clave: &str, datos: &str, ts: &str) -> Result<(), Error> {
    if clave.is_empty() {
        return Err(Error::Json {
            motivo: "residual state carries no key (clave)".to_string(),
        });
    }
    base.execute(
        "INSERT INTO estado_residual(clave, datos, ts) VALUES(?1, ?2, ?3)
         ON CONFLICT(clave) DO UPDATE SET datos = excluded.datos, ts = excluded.ts",
        params![clave, datos, ts],
    )?;
    Ok(())
}

/// Removes the state row under `clave`; an absent database reads as
/// already removed.
pub fn borrar(root: &Path, clave: &str) -> Result<(), Error> {
    let inbox = relay_core::inbox::resolve_inbox(root);
    let ruta = crate::ruta_db(&inbox);
    let Some(base) = crate::connect_if_present(&ruta) else {
        return Ok(());
    };
    base.execute("DELETE FROM estado_residual WHERE clave = ?1", [clave])?;
    Ok(())
}
