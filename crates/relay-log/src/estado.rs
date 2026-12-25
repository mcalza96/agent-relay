//! Residual per-gestion state as event-store rows (FUENTE-UNICA-S9): one
//! row per key in the `estado_residual` table of `eventos.db`.
//!
//! This replaces the rewritten JSON state files that lingered under
//! `.sesiones/` after S5–S8 (the away window, the macOS sleep cache and
//! the token-sample baseline): the table is the only source of truth for
//! new writes, readers go through [`leer`] (which answers from the table
//! and falls back to the frozen legacy file only while the table has no
//! row), and no production writer touches those files any more. Like the
//! `sesiones` facts, the row never passes through the
//! request state machine. This module is the only writer.

use std::collections::BTreeMap;
use std::path::Path;

use rusqlite::{params, Connection};

use crate::Error;

/// The state payload stored under `clave`, or `None` when the database
/// or the row is absent (callers may then fall back to the frozen legacy
/// file, which the first [`guardar`] supersedes).
#[must_use]
pub fn leer(root: &Path, clave: &str) -> Option<String> {
    let base = crate::connection_for(root)?;
    base.query_row(
        "SELECT datos FROM estado_residual WHERE clave = ?1",
        [clave],
        |fila| fila.get(0),
    )
    .ok()
}

/// The state payload stored under `clave` on an open connection, or
/// `None` when the row is absent.
#[must_use]
pub fn leer_base(base: &Connection, clave: &str) -> Option<String> {
    base.query_row(
        "SELECT datos FROM estado_residual WHERE clave = ?1",
        [clave],
        |fila| fila.get(0),
    )
    .ok()
}

/// Records `datos` under `clave` only when the key is still absent;
/// true when this call inserted the row. Unlike [`guardar`] it never
/// overwrites: two racing writers keep the first payload.
pub fn registrar_si_ausente(
    base: &Connection,
    clave: &str,
    datos: &str,
    ts: &str,
) -> Result<bool, Error> {
    if clave.is_empty() {
        return Err(Error::Json {
            motivo: "residual state carries no key (clave)".to_string(),
        });
    }
    let n = base.execute(
        "INSERT OR IGNORE INTO estado_residual(clave, datos, ts) VALUES(?1, ?2, ?3)",
        params![clave, datos, ts],
    )?;
    Ok(n > 0)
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

/// Every row whose key starts with `prefijo`, key to payload, sorted by key.
/// A missing database or table reads as no rows: callers start from empty.
#[must_use]
pub fn con_prefijo(root: &Path, prefijo: &str) -> BTreeMap<String, String> {
    let Some(base) = crate::connection_for(root) else {
        return BTreeMap::new();
    };
    let Ok(mut consulta) = base.prepare(
        "SELECT clave, datos FROM estado_residual WHERE clave LIKE ?1 || '%' ORDER BY clave",
    ) else {
        return BTreeMap::new();
    };
    let Ok(filas) = consulta.query_map([prefijo], |fila| Ok((fila.get(0)?, fila.get(1)?))) else {
        return BTreeMap::new();
    };
    filas.filter_map(Result::ok).collect()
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
