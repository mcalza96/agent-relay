//! EVENTOS-T1e/T1f, OBLIGATIONS-ONE-STORE: the obligation around
//! `relay inbox send` (`[encargo]`, `[bloqueo]`, a PM's `[decisión]`).
//!
//! Before writing, `--re M-NNN` must name an `[encargo]` still open for the
//! sender and `--objeto` must be `pr:[<repo>#]<N>[@<head>]|ticket:ID` on a
//! message that opens one (fail-closed). After delivery the answered row
//! closes and a new obligation opens its own, with its object (declared, or
//! implied by a `dev-<TICKET>` sender) and watermark.

use relay_notify::mailbox::{SendRequest, SendResult};
use std::path::{Path, PathBuf};

/// What the sender declared about the obligation.
pub struct Encargo<'a> {
    /// `--re M-NNN`: the `[encargo]` this message answers.
    pub re: Option<&'a str>,
    /// `--objeto pr:[<repo>#]<N>[@<head>]|ticket:ID`: the object whose event fulfils it.
    pub objeto: Option<&'a str>,
}

/// Refuse a wrong `--re` or `--objeto` before anything is written.
pub fn validar(
    inbox: &Path,
    to: &str,
    req: &SendRequest<'_>,
    e: &Encargo<'_>,
) -> Result<(), String> {
    if let Some(objeto) = e.objeto {
        if !relay_log::encargos::objeto_valido(objeto) {
            return Err(format!(
                "--objeto {objeto}: expected pr:[<repo>#]<N>[@<head>] or ticket:<ID>"
            ));
        }
        if !relay_avisos::encargos::abre(req.text, req.sender, to, true) {
            return Err(format!(
                "--objeto {objeto}: only a message that opens an obligation has an object \
                 ([encargo] to a PM-*, [bloqueo], or a PM's [decisión] to the PO)"
            ));
        }
        // ENCARGO-OBJETO-CERRABLE: a ticket object that can never close is
        // refused before writing (no message, no obligation). `pr:` objects
        // are untouched; without a gestion (fixtures) everything passes.
        if let Some(ticket) = objeto.strip_prefix("ticket:") {
            let gestion = gestion_de_buzon(inbox);
            if let Some(rechazo) = relay_engine::launch_check::rechazo_objeto(&gestion, ticket) {
                return Err(rechazo);
            }
        }
    }
    let Some(id) = e.re else {
        return Ok(());
    };
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).map_err(|e| e.to_string())?;
    let fila = relay_log::encargos::obtener(&base, req.sender, id).map_err(|e| e.to_string())?;
    let Some(fila) = fila else {
        return Err(format!(
            "--re {id}: no open obligation {id} owed by {}",
            req.sender
        ));
    };
    if relay_avisos::ruteo::etiqueta(req.text) == "respuesta" && !to.starts_with("PM-") {
        if let Some(objeto) = fila.objeto.as_deref() {
            return Err(format!(
                "--re {id}: se cierra solo cuando el pedido se lanza o se entrega; \
                 no respondas (tiene objeto {objeto})"
            ));
        }
    }
    Ok(())
}

/// The gestion owning `buzon`: `<gestion>/inbox` → `gestion`, else itself
/// (mirrors `skill_al_dia::gestion_de_buzon`): STATUS rows live next to the
/// inbox, so a bare inbox without them (fixtures) skips the closable check.
fn gestion_de_buzon(buzon: &Path) -> PathBuf {
    if buzon.file_name().is_some_and(|n| n == "inbox") {
        buzon
            .parent()
            .map_or_else(|| buzon.to_path_buf(), Path::to_path_buf)
    } else {
        buzon.to_path_buf()
    }
}

/// `(mailbox, id, text)` of every live message, skipping unreadable
/// mailboxes (best-effort: the main close below already ran its own checks).
fn pares_copia(inbox: &Path) -> Vec<(String, String, String)> {
    let mut pares = Vec::new();
    let Ok(buzones) = relay_notify::mailbox::mailboxes(inbox) else {
        return pares;
    };
    for buzon in buzones {
        let mensajes =
            relay_notify::mailbox::Mailbox::new(inbox, &buzon).and_then(|m| m.messages());
        let Ok(mensajes) = mensajes else { continue };
        for m in mensajes {
            pares.push((buzon.clone(), m.id, m.text));
        }
    }
    pares
}

/// Group linked to `(de, id)` through BLOQUEO-AL-DECISOR copies (M-2924).
fn grupo_copia_de(inbox: &Path, de: &str, id: &str) -> Vec<(String, String)> {
    let pares = pares_copia(inbox);
    let vista: Vec<(&str, &str, &str)> = pares
        .iter()
        .map(|(b, i, t)| (b.as_str(), i.as_str(), t.as_str()))
        .collect();
    relay_avisos::autorizacion::grupo_copia(&vista, de, id)
}

/// After a delivery, close the answered `[encargo]` and open the obligation
/// of a new one (`relay_avisos::encargos::abre`).
pub fn registrar(
    inbox: &Path,
    to: &str,
    req: &SendRequest<'_>,
    result: &SendResult,
    e: &Encargo<'_>,
) -> Result<(), String> {
    let implicito = relay_avisos::encargos::objeto_implicito(req.sender);
    let objeto = e.objeto.or(implicito.as_deref());
    let abre = !result.duplicated
        && relay_avisos::encargos::abre(req.text, req.sender, to, objeto.is_some());
    if e.re.is_none() && !abre {
        return Ok(());
    }
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).map_err(|e| e.to_string())?;
    if let Some(id) = e.re {
        let cierre = format!("respuesta {} en {to}", result.id);
        relay_log::encargos::cerrar(&base, req.sender, id, &cierre, req.when)
            .map_err(|e| e.to_string())?;
        // M-2924: la respuesta que cita la copia cierra el original y
        // viceversa: el grupo enlazado por `(orig <buzon> <M-NNN>)` cierra
        // junto. El cierre principal sigue siendo por (remitente, id).
        for (b, i) in grupo_copia_de(inbox, req.sender, id) {
            if b.as_str() == req.sender && i.as_str() == id {
                continue;
            }
            let cierre_grupo = format!("respuesta {} en {to} (grupo {id})", result.id);
            relay_log::encargos::cerrar(&base, &b, &i, &cierre_grupo, req.when)
                .map_err(|e| e.to_string())?;
        }
    }
    if abre {
        relay_log::encargos::abrir(&base, to, &result.id, req.sender, req.when, objeto)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// OBLIGACION-DEV-TERMINADO: `--re M-N` to a terminated dev never delivers
/// (nobody reads it) but closes the obligation it answers. `Ok(Some(line))`
/// when an open obligation owed by `sender` closed; `Ok(None)` when `re`
/// names none, so the caller keeps the current rejection.
pub fn cerrar_para_terminado(
    inbox: &Path,
    to: &str,
    sender: &str,
    re: &str,
    cuando: &str,
) -> Result<Option<String>, String> {
    if !to.starts_with("dev-") || !relay_avisos::encargos::solicitante_terminado(inbox, to) {
        return Ok(None);
    }
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).map_err(|e| e.to_string())?;
    let fila = relay_log::encargos::obtener(&base, sender, re).map_err(|e| e.to_string())?;
    let Some(fila) = fila else {
        return Ok(None);
    };
    if fila.de != to {
        return Ok(None);
    }
    let cierre = format!("solicitante terminado: --re {re} sin entrega a {to}");
    relay_log::encargos::cerrar(&base, sender, re, &cierre, cuando).map_err(|e| e.to_string())?;
    Ok(Some(format!(
        "{re}: obligación cerrada (solicitante terminado, sin entrega a {to})"
    )))
}
