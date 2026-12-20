//! A failed automatic merge decision as an event (APROBAR-FUERA-DE-ZONA):
//! the drainer's error used to die in stderr while its cursor advanced;
//! recording it as a fact of the order keeps the PR in the next sweep.
//! Like `gate.finished` and the `aviso` facts, it never passes through the
//! request state machine and never touches a projection.

use rusqlite::{params, Connection, TransactionBehavior};

use crate::Error;

/// Event type of one failed automatic merge decision.
pub const TIPO: &str = "merge.auto_fallo";

/// Actor recorded on the fact.
pub const ACTOR: &str = "merge_auto";

/// Records that the sweep could not decide `pr` at `head` for `pedido`,
/// with the error as motive, and returns the event id. The `pedido` column
/// is the order itself, so [`crate::consultas::pedidos_desde`] names it
/// again on the next sweep and the PR is retried instead of skipped.
pub fn registrar(
    base: &mut Connection,
    pedido: &str,
    pr: u64,
    head: Option<&str>,
    motivo: &str,
    ts: &str,
) -> Result<i64, Error> {
    let tx = base.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let id = crate::consultas::next_event_id(&tx)?;
    let datos = serde_json::json!({"pr": pr, "head": head, "motivo": motivo});
    tx.execute(
        "INSERT INTO eventos(pedido, intento, tipo, datos, actor, ts, origen)
         VALUES(?1, NULL, ?2, ?3, ?4, ?5, ?6)",
        params![
            pedido,
            TIPO,
            datos.to_string(),
            ACTOR,
            crate::ts_utc(ts),
            format!("{TIPO}:{id}")
        ],
    )?;
    tx.commit()?;
    Ok(id)
}
