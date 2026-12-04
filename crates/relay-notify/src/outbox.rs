//! Outbox idempotente: el único origen de los IDs `M-NNN` (RUST-30).
//!
//! Una tabla SQLite con `AUTOINCREMENT` da IDs distintos y crecientes incluso
//! con cuatro procesos escribiendo: `busy_timeout` hace que se turnen y la
//! clave `UNIQUE` convierte un reenvío en un no-op. El escritor del `.md` es
//! `Buzon`, que toma el candado de archivo antes de reservar el ID.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension};

use crate::Error;

/// Clave de dedup: `(pedido, evento, destinatario)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clave {
    pub pedido: String,
    pub evento: String,
    pub destinatario: String,
}

impl Clave {
    /// Texto canónico, con separador que no aparece en los IDs de pedido.
    #[must_use]
    pub fn texto(&self) -> String {
        format!(
            "{}\u{1f}{}\u{1f}{}",
            self.pedido, self.evento, self.destinatario
        )
    }
}

/// Resultado de reservar un ID: `nuevo == false` significa reenvío idempotente.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reserva {
    pub id: i64,
    pub nuevo: bool,
}

/// El outbox bajo `<raiz>/.relay/avisos.db`.
pub struct Outbox {
    base: Connection,
}

impl Outbox {
    /// Abre (o crea) el outbox en modo WAL.
    pub fn abrir(raiz: &Path) -> Result<Self, Error> {
        let ruta: PathBuf = raiz.join(".relay").join("avisos.db");
        if let Some(padre) = ruta.parent() {
            std::fs::create_dir_all(padre).map_err(|e| Error::Io {
                ruta: padre.display().to_string(),
                motivo: e.to_string(),
            })?;
        }
        let base = Connection::open(&ruta)?;
        base.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA busy_timeout=5000;
             CREATE TABLE IF NOT EXISTS outbox(
               id INTEGER PRIMARY KEY AUTOINCREMENT,
               clave TEXT NOT NULL UNIQUE,
               pedido TEXT NOT NULL,
               evento TEXT NOT NULL,
               destinatario TEXT NOT NULL
             );",
        )?;
        Ok(Self { base })
    }

    /// Ajusta el autoincrement para que el próximo ID supere `minimo`.
    ///
    /// Necesario cuando el buzón ya traía filas (o un archivo archivado) y el
    /// outbox es nuevo: el ID no puede repetir el de una fila existente.
    pub fn asegurar_minimo(&self, minimo: i64) -> Result<(), Error> {
        self.base.execute(
            "INSERT INTO sqlite_sequence(name, seq)
             SELECT 'outbox', ?1 WHERE NOT EXISTS
               (SELECT 1 FROM sqlite_sequence WHERE name='outbox');",
            [minimo],
        )?;
        self.base.execute(
            "UPDATE sqlite_sequence SET seq = MAX(seq, ?1) WHERE name='outbox';",
            [minimo],
        )?;
        Ok(())
    }

    /// Reserva el ID de un envío. Un reenvío con la misma clave devuelve el ID
    /// original y `nuevo = false`; el llamador no escribe entonces otra fila.
    pub fn reservar(&self, clave: &Clave) -> Result<Reserva, Error> {
        let texto = clave.texto();
        let cambiados = self.base.execute(
            "INSERT OR IGNORE INTO outbox(clave, pedido, evento, destinatario)
             VALUES (?1, ?2, ?3, ?4);",
            rusqlite::params![texto, clave.pedido, clave.evento, clave.destinatario],
        )?;
        if cambiados == 1 {
            return Ok(Reserva {
                id: self.base.last_insert_rowid(),
                nuevo: true,
            });
        }
        let id = self
            .base
            .query_row(
                "SELECT id FROM outbox WHERE clave=?1;",
                [&texto],
                |fila| fila.get::<_, i64>(0),
            )
            .optional()?
            .ok_or_else(|| Error::SinId(clave.texto()))?;
        Ok(Reserva { id, nuevo: false })
    }
}
