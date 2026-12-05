//! Esquema y apertura de `eventos.db` (SQLite WAL, escritor unico).
//!
//! Tablas: `eventos` (append-only, `origen UNIQUE`), `pedidos` (proyeccion) y
//! `outbox` (avisos idempotentes por `clave`) y `obligaciones` (vencimientos
//! que `relay avisos pasar` escala una vez). Ningun otro crate escribe aqui.

use std::path::{Path, PathBuf};

use rusqlite::Connection;

use crate::Error;

/// Nombre del archivo bajo `<raiz de inbox>/.relay/`.
pub const NOMBRE_DB: &str = "eventos.db";

const DDL: &str = "
CREATE TABLE IF NOT EXISTS eventos(
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  pedido TEXT NOT NULL,
  intento TEXT,
  tipo TEXT NOT NULL,
  datos TEXT NOT NULL,
  actor TEXT NOT NULL,
  ts TEXT NOT NULL,
  origen TEXT NOT NULL UNIQUE
);
CREATE TABLE IF NOT EXISTS pedidos(
  id TEXT PRIMARY KEY,
  datos TEXT NOT NULL,
  ts TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS outbox(
  clave TEXT PRIMARY KEY,
  destinatario TEXT NOT NULL,
  cuerpo TEXT NOT NULL,
  entregado_ts TEXT
);
CREATE TABLE IF NOT EXISTS obligaciones(
  pedido TEXT NOT NULL,
  dueno TEXT NOT NULL,
  nominal TEXT NOT NULL,
  abierta_ts TEXT NOT NULL,
  PRIMARY KEY(pedido, dueno, nominal)
);
CREATE TABLE IF NOT EXISTS recibos(
  id TEXT PRIMARY KEY,
  datos TEXT NOT NULL,
  huella TEXT NOT NULL,
  sufijo TEXT NOT NULL,
  ts TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_eventos_pedido ON eventos(pedido);
-- RUST-67: las consultas leen la proyeccion sin barrerla. Cada indice cubre
-- una consulta (`EXPLAIN QUERY PLAN` en `tests/consultas.rs`): igualdad de
-- sufijo mas expresion para no tocar mas de O(resultado) filas.
CREATE INDEX IF NOT EXISTS idx_recibos_pr
  ON recibos(sufijo, json_extract(datos, '$.pr'), json_extract(datos, '$.status'));
CREATE INDEX IF NOT EXISTS idx_recibos_estado
  ON recibos(sufijo, json_extract(datos, '$.status'));
CREATE INDEX IF NOT EXISTS idx_recibos_linea
  ON recibos(sufijo, json_extract(datos, '$.linea'), json_extract(datos, '$.status'));
";

/// `<raiz de inbox>/.relay/eventos.db`.
#[must_use]
pub fn ruta_db(raiz_inbox: &Path) -> PathBuf {
    raiz_inbox.join(".relay").join(NOMBRE_DB)
}

/// Abre (o crea) la base en modo WAL con espera ante contienda.
///
/// `busy_timeout` hace que dos escritores se turnen en vez de fallar al
/// primer `SQLITE_BUSY`: el criterio de 2×500 hilos se apoya en esto mas
/// `BEGIN IMMEDIATE` en `registrar`.
pub fn conectar(ruta: &Path) -> Result<Connection, Error> {
    if let Some(padre) = ruta.parent() {
        std::fs::create_dir_all(padre).map_err(|e| Error::Io {
            ruta: padre.display().to_string(),
            motivo: e.to_string(),
        })?;
    }
    let base = Connection::open(ruta)?;
    base.execute_batch(
        "PRAGMA journal_mode=WAL;
         PRAGMA busy_timeout=5000;
         PRAGMA foreign_keys=ON;",
    )?;
    base.execute_batch(DDL)?;
    Ok(base)
}
