//! One-off migration (EVENTOS-SIN-COPIAS): trims the old fat events to the
//! slim format and returns the freed pages to the file system.
//!
//! * `gate.finished`: per-test detail moves to the sidecar beside the log,
//!   the event keeps verdict, failed-test names and the log path.
//! * `recibo.escrito`: each receipt keeps only the keys that changed with
//!   respect to the previous receipt of the same request (the current state
//!   stays in the `recibos` table).
//! * Any other event over the cap is shrunk by [`crate::acotar::acotar`].

use rusqlite::{params, Connection};
use serde_json::Value;

use crate::acotar::{acotar, delta, TOPE_EVENTO};
use crate::Error;

const RECIBO: &str = "recibo.escrito";
const GATE: &str = "gate.finished";

/// Rewrites every event row that is not in the slim format. Idempotent.
pub(crate) fn reducir(base: &mut Connection) -> Result<(), Error> {
    let tx = base.transaction()?;
    let filas: Vec<(i64, String, String, String)> = {
        let mut stmt = tx.prepare(
            "SELECT id, COALESCE(pedido,''), tipo, datos FROM eventos
             WHERE tipo IN (?1, ?2) OR length(datos) > ?3 ORDER BY id",
        )?;
        let it = stmt.query_map(params![RECIBO, GATE, TOPE_EVENTO as i64], |f| {
            Ok((f.get(0)?, f.get(1)?, f.get(2)?, f.get(3)?))
        })?;
        it.collect::<Result<_, _>>()?
    };
    let mut previo: std::collections::HashMap<String, Value> = std::collections::HashMap::new();
    for (id, pedido, tipo, datos) in filas {
        let Ok(valor) = serde_json::from_str::<Value>(&datos) else {
            continue;
        };
        let mut nuevo = match tipo.as_str() {
            GATE => crate::gate::compactar(&valor),
            RECIBO => {
                let d = previo
                    .get(&pedido)
                    .map_or_else(|| valor.clone(), |p| delta(p, &valor));
                previo.insert(pedido.clone(), valor);
                d
            }
            _ => valor,
        };
        acotar(&mut nuevo);
        let texto = nuevo.to_string();
        if texto != datos {
            tx.execute(
                "UPDATE eventos SET datos = ?1 WHERE id = ?2",
                params![texto, id],
            )?;
        }
    }
    tx.commit()?;
    base.execute_batch("PRAGMA auto_vacuum = INCREMENTAL; VACUUM; PRAGMA incremental_vacuum;")?;
    Ok(())
}
