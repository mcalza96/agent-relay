//! One head-vigency filter at the send point (AVISO-HEAD-VIGENTE): a notice
//! about a head the order already left is not written to any mailbox. The
//! events stay in the log; only the message is dropped.
//!
//! Every system sender goes through [`crate::envio::enviar`], so the rule
//! lives here once instead of in each emitter. It reads the order's own
//! events: the last `PrAbierta`/`Devuelto`/`Reintentado` decides whether a
//! registered head is still current.

use crate::envio::Envio;
use relay_core::ticket_id::ticket_de_pedido;
use rusqlite::{params, Connection};
use std::path::Path;

/// Exact ticket prefix of a pedido (`T-1--PM--stamp` -> `T-1`): the SQL
/// comparison, never `LIKE` (which would read `_` and `%` in a name as
/// wildcards).
const PREFIJO: &str = "substr(pedido, 1, length(?1) + 2) = ?1 || '--'";

/// Ticket prefixes this notice speaks about: its `ticket` field and the
/// order a `revision:<pedido>` object names.
fn tickets(envio: &Envio<'_>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |t: &str| {
        let Some(t) = ticket_de_pedido(t) else {
            return;
        };
        if !out.iter().any(|v| v == &t) {
            out.push(t);
        }
    };
    if let Some(t) = envio.ticket {
        add(t);
    }
    if let Some(pedido) = envio.objeto.and_then(|o| o.strip_prefix("revision:")) {
        add(pedido);
    }
    out
}

/// PR number the notice names: its `pr` field or a `pr:<repo>#<N>@<head>` /
/// `pr:<N>@<head>` object.
fn pr_de(envio: &Envio<'_>) -> Option<u64> {
    if let Some(pr) = envio.pr.filter(|p| *p > 0) {
        return Some(pr);
    }
    let resto = envio.objeto?.strip_prefix("pr:")?;
    resto
        .split('@')
        .next()?
        .rsplit('#')
        .next()?
        .parse()
        .ok()
        .filter(|p| *p > 0)
}

/// Adds the ticket of every order the PR names, when the notice names no
/// ticket of its own.
fn tickets_del_pr(base: &Connection, envio: &Envio<'_>, out: &mut Vec<String>) {
    let Some(pr) = pr_de(envio) else {
        return;
    };
    for pedido in relay_log::pedidos_de_pr(base, pr as i64).unwrap_or_default() {
        let Some(t) = ticket_de_pedido(&pedido) else {
            continue;
        };
        if !out.iter().any(|v| v == &t) {
            out.push(t);
        }
    }
}

/// Whether `head` is still the current head of `ticket`: `None` when the log
/// cannot tell. A head never registered is not called stale: its notice may
/// be the first word of a delivery that has no `PrAbierta` yet.
fn vigente_en(base: &Connection, ticket: &str, head: &str) -> Option<bool> {
    let mut consulta = base
        .prepare(&format!(
            "SELECT tipo, json_extract(datos, '$.PrAbierta.head') FROM eventos
              WHERE tipo IN ('PrAbierta','Devuelto','Reintentado')
                AND (pedido = ?1 OR {PREFIJO})
              ORDER BY id DESC LIMIT 1"
        ))
        .ok()?;
    let (tipo, pr_head) = consulta
        .query_row(params![ticket], |fila| {
            Ok((fila.get::<_, String>(0)?, fila.get::<_, Option<String>>(1)?))
        })
        .ok()?;
    match (tipo.as_str(), pr_head) {
        ("PrAbierta", Some(h)) if h == head => Some(true),
        ("PrAbierta", None) => None,
        // A newer `PrAbierta`, a return or a retry: stale only if this head
        // was ever registered (otherwise it is a delivery still to register).
        _ => {
            let registrado: i64 = base
                .query_row(
                    &format!(
                        "SELECT COUNT(*) FROM eventos
                          WHERE tipo = 'PrAbierta'
                            AND json_extract(datos, '$.PrAbierta.head') = ?2
                            AND (pedido = ?1 OR {PREFIJO})"
                    ),
                    params![ticket, head],
                    |fila| fila.get(0),
                )
                .unwrap_or(0);
            (registrado > 0).then_some(false)
        }
    }
}

/// Whether the notice is still about a current head, so `enviar` may write
/// it. No head, a head that is not a SHA (other facts ride the same field),
/// or no order to check all answer `true`: the filter drops only what the
/// log proves stale.
#[must_use]
pub fn aviso_vigente(root: &Path, envio: &Envio<'_>) -> bool {
    let Some(head) = envio.head else {
        return true;
    };
    if relay_core::ids::Sha::nuevo(head).is_err() {
        return true;
    }
    let Some(base) = relay_log::connect_if_present(&relay_log::ruta_db(root)) else {
        return true;
    };
    let mut tickets = tickets(envio);
    if tickets.is_empty() {
        tickets_del_pr(&base, envio, &mut tickets);
    }
    if tickets.is_empty() {
        return true;
    }
    let mut stale = false;
    for ticket in &tickets {
        match vigente_en(&base, ticket, head) {
            Some(true) => return true,
            Some(false) => stale = true,
            None => {}
        }
    }
    !stale
}
