//! Open PM lines as event-store rows (FUENTE-UNICA-S8): one row per line
//! in the `lineas` table of `eventos.db`, upserted by line name.
//!
//! This replaces the `.lineas/*.json` record files: the table is the only
//! source of truth, readers go through
//! [`crate::consultas::lineas_todas`] (the frozen legacy files only fill
//! lines opened before the cut), and no production writer touches the
//! `.lineas` directory any more. Like the `gate` and `sesiones` facts,
//! the row never passes through the request state machine. This module is
//! the only writer.

use std::path::Path;

use rusqlite::{params, Connection};
use serde_json::Value;

use crate::Error;

/// Records the line `record` (a JSON object carrying its `linea` name),
/// replacing any previous row for the same name.
pub fn registrar(base: &Connection, record: &Value, ts: &str) -> Result<(), Error> {
    let nombre = record
        .get("linea")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| Error::Json {
            motivo: "line record carries no name (linea)".to_string(),
        })?;
    base.execute(
        "INSERT INTO lineas(nombre, datos, ts) VALUES(?1, ?2, ?3)
         ON CONFLICT(nombre) DO UPDATE SET datos = excluded.datos, ts = excluded.ts",
        params![nombre, record.to_string(), ts],
    )?;
    Ok(())
}

/// Opens the event database of `root` (a gestion or an inbox root) only
/// when the file already exists; readers never create it.
#[must_use]
pub fn connection_for(root: &Path) -> Option<Connection> {
    let inbox = relay_core::inbox::resolve_inbox(root);
    crate::connect_if_present(&crate::ruta_db(&inbox))
}

/// Records one line in the database of `root` (creating it through the
/// single schema owner when absent): the line writers' only door.
pub fn record_at(root: &Path, record: &Value) -> Result<(), Error> {
    let inbox = relay_core::inbox::resolve_inbox(root);
    let base = crate::conectar(&crate::ruta_db(&inbox))?;
    registrar(&base, record, &relay_core::tiempo::ahora_iso())
}
