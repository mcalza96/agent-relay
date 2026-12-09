//! Message trace (TRAZA-AVISO): facts about one mailbox message.
//!
//! A message `M-NNN` of mailbox `B` keys its facts as `aviso:B:M-NNN` in the
//! `pedido` column. Each fact enters once per actor (`origen` is unique), so
//! re-running a reader never duplicates it. These rows never pass through
//! the transition table and never touch a projection.

use rusqlite::{params, Connection};
use serde_json::Value;

use crate::Error;

/// The addressee's session showed the message in its own turn.
pub const TIPO_VISTO: &str = "aviso.visto";

/// `pedido` key of a message's facts.
#[must_use]
pub fn clave(buzon: &str, id: &str) -> String {
    format!("aviso:{buzon}:{id}")
}

/// One recorded fact of a message.
#[derive(Debug, Clone, PartialEq)]
pub struct Hecho {
    pub tipo: String,
    pub datos: Value,
    pub actor: String,
    pub ts: String,
}

/// Records `tipo` for message `id` of `buzon`; false when that actor had
/// already recorded it.
pub fn registrar(
    base: &Connection,
    buzon: &str,
    id: &str,
    tipo: &str,
    datos: &Value,
    actor: &str,
    ts: &str,
) -> Result<bool, Error> {
    let origen = format!("{tipo}:{buzon}:{id}:{actor}");
    let n = base.execute(
        "INSERT OR IGNORE INTO eventos(pedido, intento, tipo, datos, actor, ts, origen)
         VALUES(?1, NULL, ?2, ?3, ?4, ?5, ?6)",
        params![clave(buzon, id), tipo, datos.to_string(), actor, ts, origen],
    )?;
    Ok(n > 0)
}

/// Every fact of message `id` of `buzon`, oldest first.
pub fn hechos(base: &Connection, buzon: &str, id: &str) -> Result<Vec<Hecho>, Error> {
    let mut q =
        base.prepare("SELECT tipo, datos, actor, ts FROM eventos WHERE pedido = ?1 ORDER BY id")?;
    let filas = q.query_map([clave(buzon, id)], |f| {
        let datos: String = f.get(1)?;
        Ok(Hecho {
            tipo: f.get(0)?,
            datos: serde_json::from_str(&datos).unwrap_or(Value::Null),
            actor: f.get(2)?,
            ts: f.get(3)?,
        })
    })?;
    Ok(filas.collect::<Result<_, _>>()?)
}
