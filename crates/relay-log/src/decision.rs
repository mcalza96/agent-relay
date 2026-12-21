//! Hand decisions about a ticket (`ticket.decidido`, FUENTE-UNICA step 2).
//!
//! A manual board decision (`deferred`/`dropped`/`returned` plus its note,
//! or a reactivation back to the derived state) is an append-only event
//! here, never a cell someone edits in `STATUS.md`. The board derivation
//! reads the latest decision per ticket as the written state; the
//! generated `STATUS.md` view renders it back into the State cell.
//!
//! Like the check heartbeat (`registrar_latido`), recording a decision
//! inserts the event row only: it does not touch the request projection
//! or the `pedidos` table. `pedido` carries the ticket id and `datos`
//! carries `{ticket, state, note}`.

use std::collections::BTreeMap;

use rusqlite::{params, Connection, TransactionBehavior};
use serde_json::{json, Value};

use crate::{Error, Origen};

/// Event type of a hand decision about a ticket.
pub const TICKET_DECIDIDO: &str = "ticket.decidido";

/// One hand decision: the latest `ticket.decidido` event of a ticket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TicketDecision {
    /// Ticket id the decision is about.
    pub ticket: String,
    /// Decided state (`deferred`, `dropped`, `returned`, or the derived
    /// state a reactivation returns to).
    pub state: String,
    /// The reason given with the decision (`--nota`).
    pub note: String,
    /// Event timestamp (RFC 3339).
    pub ts: String,
    /// Who recorded the decision.
    pub actor: String,
}

/// Records one hand decision as a `ticket.decidido` event and returns the
/// event id. The caller owns the `origen` (a prefix numbered here, inside
/// the transaction, unless it is deliberately fixed) and the clock, like
/// every writer at the CLI edge.
pub fn record_ticket_decision(
    base: &mut Connection,
    ticket: &str,
    state: &str,
    note: &str,
    ts: &str,
    actor: &str,
    origen: impl Into<Origen>,
) -> Result<i64, Error> {
    let datos = json!({"ticket": ticket, "state": state, "note": note}).to_string();
    let ts = crate::ts_utc(ts);
    let tx = base.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let origen = origen.into().resolver(&tx)?;
    tx.execute(
        "INSERT INTO eventos(pedido, intento, tipo, datos, actor, ts, origen)
         VALUES(?1, NULL, ?2, ?3, ?4, ?5, ?6)",
        params![ticket, TICKET_DECIDIDO, datos, actor, ts, origen],
    )?;
    let id = tx.last_insert_rowid();
    tx.commit()?;
    Ok(id)
}

/// The latest decision of every ticket that has one, keyed by ticket.
///
/// Reads the append-only log newest-first and keeps the first event per
/// ticket, so a later decision (for example a reactivation) supersedes
/// an earlier one by construction.
pub fn latest_ticket_decisions(
    base: &Connection,
) -> Result<BTreeMap<String, TicketDecision>, Error> {
    let mut consulta = base.prepare(
        "SELECT ticket, datos, actor, ts FROM eventos
         WHERE tipo = ?1 ORDER BY id DESC",
    )?;
    let filas = consulta.query_map([TICKET_DECIDIDO], |fila| {
        Ok((
            fila.get::<_, String>(0)?,
            fila.get::<_, String>(1)?,
            fila.get::<_, String>(2)?,
            fila.get::<_, String>(3)?,
        ))
    })?;
    let mut out: BTreeMap<String, TicketDecision> = BTreeMap::new();
    for fila in filas {
        let (ticket, texto, actor, ts) = fila.map_err(Error::Sql)?;
        if out.contains_key(&ticket) {
            continue;
        }
        let datos: Value = serde_json::from_str(&texto).unwrap_or(Value::Null);
        let campo = |clave: &str| {
            datos
                .get(clave)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let nombre = {
            let desde_datos = campo("ticket");
            if desde_datos.is_empty() {
                ticket.clone()
            } else {
                desde_datos
            }
        };
        out.entry(nombre).or_insert(TicketDecision {
            ticket: ticket.clone(),
            state: campo("state"),
            note: campo("note"),
            ts,
            actor,
        });
    }
    Ok(out)
}
