//! Mail to a finished agent bounces instead of dying unread (CORREO-REBOTE).
//!
//! A `dev-<ticket>` mailbox whose run already ended can never answer: every
//! unread row is returned to its sender as an `[aviso]` carrying the original
//! id and the reason (`el destinatario terminó: <estado>`), and marked read
//! in the dead mailbox. An `[encargo]` that opened a commitment with an
//! object closes it as `rebotado` in the same act, so it never waits for its
//! due date. Rows already bounced are read and never sent twice; a failed
//! send leaves the row unread for the next pass.

use std::path::Path;

use relay_notify::format::is_valid_name;
use relay_notify::mailbox::{Mailbox, SendRequest};
use rusqlite::Connection;
use serde_json::Value;

use crate::ruteo::SISTEMA;
use crate::Error;

/// Sender of the bounce: a system sender, so it opens no new obligation.
pub const REMITENTE: &str = "motor";

/// The bounce text: `[aviso]` with the original id, the mailbox it bounced
/// from (ids repeat between mailboxes) and the reason.
#[must_use]
pub fn texto_de_rebote(buzon: &str, id: &str, estado: &str) -> String {
    format!("[aviso] {id} rebotado de {buzon}: el destinatario terminó: {estado}")
}

/// Reason a bounce carries: the state of the last run of the mailbox's
/// ticket, the receipt winning over the launch-log line; `terminado` when
/// neither names one.
fn estado_del_buzon_muerto(
    lanzamientos: &[Value],
    entregas: &[(String, Value)],
    buzon: &str,
) -> String {
    let ticket = buzon.strip_prefix("dev-").unwrap_or(buzon);
    let mut ultimo: Option<(String, String)> = None;
    for fila in lanzamientos {
        if fila.get("ticket").and_then(Value::as_str) != Some(ticket) {
            continue;
        }
        let campo = |k: &str| {
            fila.get(k)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        ultimo = Some((campo("id"), campo("status")));
    }
    let (id, de_log) = ultimo.unwrap_or_default();
    let de_recibo = entregas
        .iter()
        .find(|(rid, _)| rid == &id)
        .and_then(|(_, doc)| {
            doc.get("status")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .filter(|s| !s.is_empty());
    let estado = de_recibo.unwrap_or(de_log);
    if estado.is_empty() {
        "terminado".to_string()
    } else {
        estado
    }
}

/// One pass over the dead `dev-` mailboxes: bounce their unread mail and
/// close the object commitments it opened as `rebotado`. `terminado` is the
/// engine predicate (the one that refuses a send to that mailbox). Returns
/// one line per bounced mailbox.
pub fn pasar(
    base: &Connection,
    raiz: &Path,
    cuando: &str,
    terminado: &dyn Fn(&str) -> bool,
) -> Result<Vec<String>, Error> {
    // The liveness predicate (launch log, sessions, receipts) is asked only
    // for a mailbox that still has unread mail: most historical ones have
    // nothing left.
    let mut muertos: Vec<(String, Vec<relay_log::buzon::Row>)> = Vec::new();
    for buzon in relay_notify::mailbox::mailboxes(raiz)? {
        if !buzon.starts_with("dev-") {
            continue;
        }
        // One shared connection: a fold per mailbox, no per-mailbox open.
        let pendientes: Vec<relay_log::buzon::Row> = relay_log::buzon::live(base, &buzon)?
            .into_iter()
            .filter(|r| r.read.is_none())
            .collect();
        if !pendientes.is_empty() && terminado(&buzon) {
            muertos.push((buzon, pendientes));
        }
    }
    let mut lineas = Vec::new();
    if muertos.is_empty() {
        return Ok(lineas);
    }
    // One read for the whole pass, not one per bounced mailbox.
    let lanzamientos = relay_log::launches_at(raiz);
    let entregas = relay_log::show_deliveries(Some(base), raiz);
    for (buzon, pendientes) in muertos {
        let estado = estado_del_buzon_muerto(&lanzamientos, &entregas, &buzon);
        let mut cerrados = Vec::new();
        for mensaje in pendientes {
            // An object commitment held by the dead mailbox ends with its
            // mail, not with its due date.
            if let Some(e) = relay_log::compromiso::obtener(base, &buzon, &mensaje.id)? {
                if e.objeto.is_some() {
                    relay_log::compromiso::cerrar(base, &buzon, &mensaje.id, "rebotado", cuando)?;
                }
            }
            if mensaje.sender != buzon
                && is_valid_name(&mensaje.sender)
                && !SISTEMA.contains(&mensaje.sender.as_str())
            {
                let aviso = crate::ruteo::marcado(&texto_de_rebote(&buzon, &mensaje.id, &estado));
                Mailbox::new(raiz, &mensaje.sender)?.send(&SendRequest {
                    sender: REMITENTE,
                    text: &aviso,
                    when: cuando,
                    ticket: "",
                    event: Some(&format!("rebote:{buzon}:{}:{}", mensaje.id, mensaje.sent)),
                })?;
            }
            cerrados.push(mensaje.id);
        }
        Mailbox::new(raiz, &buzon)?.ack(&cerrados, cuando, REMITENTE)?;
        lineas.push(format!("rebote {buzon}: {} devueltos", cerrados.len()));
    }
    Ok(lineas)
}
