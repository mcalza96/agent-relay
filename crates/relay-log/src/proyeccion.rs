//! Proyeccion del pedido: lectura y escritura de la tabla `pedidos`.
//!
//! La proyeccion es derivada (se reconstruye desde `eventos`); solo
//! `registrar` la escribe, siempre dentro de su transaccion.

use relay_core::estado::Pedido;
use relay_core::ids::PedidoId;
use rusqlite::{params, Connection};

use crate::Error;

/// Lee la proyeccion (`None` si el pedido aun no existe).
pub fn leer(base: &Connection, pedido: &PedidoId) -> Result<Option<Pedido>, Error> {
    let mut consulta = base.prepare("SELECT datos FROM pedidos WHERE id = ?1")?;
    let mut filas = consulta.query([pedido.as_str()])?;
    match filas.next()? {
        None => Ok(None),
        Some(fila) => {
            let texto: String = fila.get(0)?;
            serde_json::from_str(&texto)
                .map(Some)
                .map_err(|e| Error::Json {
                    motivo: e.to_string(),
                })
        }
    }
}

/// Guarda la proyeccion (inserta o reemplaza). El llamador trae la `tx`.
pub fn guardar(tx: &rusqlite::Transaction<'_>, pedido: &Pedido, ts: &str) -> Result<(), Error> {
    let texto = serde_json::to_string(pedido).map_err(|e| Error::Json {
        motivo: e.to_string(),
    })?;
    let ts = crate::ts_utc(ts);
    tx.execute(
        "INSERT INTO pedidos(id, datos, ts) VALUES(?1, ?2, ?3)
         ON CONFLICT(id) DO UPDATE SET datos = excluded.datos, ts = excluded.ts",
        params![pedido.id().as_str(), texto, ts],
    )?;
    Ok(())
}

/// Genesis: deja la proyeccion inicial sin tocar `eventos` ni `outbox`.
///
/// La usa quien lanza el pedido antes del primer `Lanzado`; el resto del
/// flujo solo pasa por `registrar`.
pub fn sembrar(tx: &rusqlite::Transaction<'_>, pedido: &Pedido, ts: &str) -> Result<(), Error> {
    let texto = serde_json::to_string(pedido).map_err(|e| Error::Json {
        motivo: e.to_string(),
    })?;
    let ts = crate::ts_utc(ts);
    tx.execute(
        "INSERT OR IGNORE INTO pedidos(id, datos, ts) VALUES(?1, ?2, ?3)",
        params![pedido.id().as_str(), texto, ts],
    )?;
    Ok(())
}
