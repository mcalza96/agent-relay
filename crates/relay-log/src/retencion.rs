//! Retention of dev session logs (`<id>.out` / `<id>.out.err`).
//!
//! When a request reaches a terminal state its session logs are no longer
//! needed. They are deleted, except the last [`COLA_ERR_MAX`] bytes of the
//! error stream when the session ended in error (`discarded`), which stay in
//! the same `.err` file, truncated. One migration applies the same rule once
//! to the terminal requests that already exist.

use rusqlite::Connection;
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::consultas::{es_final, normalizar};
use crate::Error;

/// Bytes of the `.err` tail kept after an errored session.
pub const COLA_ERR_MAX: u64 = 64 * 1024;

/// Applies the retention rule to one request. Missing files are fine.
pub fn retener_logs(raiz: &Path, id: &str, status: &str) {
    if !es_final(status) {
        return;
    }
    let dir = raiz.join(".lanzar");
    let _ = fs::remove_file(dir.join(format!("{id}.out")));
    let err = dir.join(format!("{id}.out.err"));
    let legado = dir.join(format!("{id}.err"));
    let _ = fs::remove_file(&legado);
    if normalizar(status) == "discarded" {
        let _ = truncar_a_cola(&err);
    } else {
        let _ = fs::remove_file(&err);
    }
}

fn truncar_a_cola(ruta: &Path) -> std::io::Result<()> {
    let largo = match fs::metadata(ruta) {
        Ok(m) => m.len(),
        Err(_) => return Ok(()),
    };
    if largo == 0 {
        return fs::remove_file(ruta);
    }
    if largo <= COLA_ERR_MAX {
        return Ok(());
    }
    let mut f = fs::File::open(ruta)?;
    f.seek(SeekFrom::Start(largo - COLA_ERR_MAX))?;
    let mut cola = Vec::new();
    (&mut f).take(COLA_ERR_MAX).read_to_end(&mut cola)?;
    drop(f);
    let mut o = fs::File::create(ruta)?;
    o.write_all(&cola)
}

/// One-time migration: applies [`retener_logs`] to every terminal row.
pub(crate) fn migrar_logs(base: &Connection, raiz: &Path) -> Result<(), Error> {
    if !raiz.join(".lanzar").is_dir() {
        return Ok(());
    }
    let mut stmt =
        base.prepare("SELECT id, COALESCE(json_extract(datos, '$.status'), '') FROM recibos")?;
    let filas = stmt
        .query_map([], |f| Ok((f.get::<_, String>(0)?, f.get::<_, String>(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    for (id, status) in filas {
        retener_logs(raiz, &id, &status);
    }
    Ok(())
}
