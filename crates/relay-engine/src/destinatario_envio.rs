//! Wiring of `destinatario` to the disk and the harness (IO half).
//!
//! Pure rules live in [`super::destinatario`]; here the launch log, the
//! processed-devs file, the delivery scan and the opencode port answer.
//! Only caller: the native `relay inbox send`.

use std::collections::HashSet;
use std::path::Path;

use relay_avisos::ruteo::SISTEMA;
use serde_json::Value;

use super::destinatario::dev_vivo;
use super::destinatario::{
    alias_de_rol, error, es_terminal, nombres_validos, registro,
    tiene_buzon_posible as buzon_posible, Lanzamiento,
};
/// Launch records ([`relay_log::lanzamientos_todos`], FUENTE-UNICA-S6):
/// the table row overlaid on the frozen log line per id; broken lines are
/// skipped, like Python.
pub fn lanzamientos_de(inbox: &Path) -> Vec<Lanzamiento> {
    let mut salida = Vec::new();
    for valor in relay_log::lanzamientos_todos(
        relay_log::connect_if_present(&relay_log::ruta_db(inbox)).as_ref(),
        inbox,
    ) {
        if !valor.is_object() {
            continue;
        }
        let campo = |clave: &str| {
            valor
                .get(clave)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        salida.push(Lanzamiento {
            id: campo("id"),
            sesion: campo("session"),
            estado: campo("status"),
            ticket: campo("ticket"),
        });
    }
    salida
}

/// Devs the reap already processed (FUENTE-UNICA-S7: the `aviso_dev`
/// table in `eventos.db`; the retired `.lanzar/.aviso-dev` file moves in
/// once): they never run again.
pub fn procesados_de(inbox: &Path) -> HashSet<String> {
    relay_log::notice::devs_notified(inbox)
        .into_iter()
        .collect()
}

/// Whether the harness sees `sesion` running a turn right now. Without a
/// reachable store nothing is busy (same fail-closed as the send check).
fn sesion_ocupada(sesion: &str) -> bool {
    use relay_core::entorno::Sistema;
    use relay_harness::sesion::{Estado, ObservarSesion, Opencode};
    Opencode::del_entorno(&Sistema)
        .as_ref()
        .and_then(|puerto| puerto.estado(sesion).ok())
        .is_some_and(|estado| estado == Estado::Ocupada)
}

/// Whether the harness sees `sesion` alive but idle (its turn ended). An
/// unreadable store is not idle: the caller fails closed.
#[must_use]
pub fn sesion_inactiva(sesion: &str) -> bool {
    use relay_core::entorno::Sistema;
    use relay_harness::sesion::{Estado, ObservarSesion, Opencode};
    Opencode::del_entorno(&Sistema)
        .as_ref()
        .and_then(|puerto| puerto.estado(sesion).ok())
        .is_some_and(|estado| estado == Estado::Inactiva)
}

/// Raw `status` of the receipt of `pid` (table row first, then the live,
/// then the archived legacy file for gap ids — through the single reader
/// in relay-log). `None` when no readable receipt carries one.
#[must_use]
pub fn estado_recibo(inbox: &Path, pid: &str) -> Option<String> {
    crate::receipt_base::show(inbox, pid)
        .and_then(|v| v.get("status").and_then(Value::as_str).map(str::to_string))
}

/// A `dev-` mailbox nobody can answer: the same predicate that refuses the
/// send below (OBLIGACION-DEV-TERMINADO). The motor and the `--re` shortcut
/// close the obligation on it instead of reminding or delivering.
#[must_use]
pub fn dev_terminado(inbox: &Path, destino: &str) -> bool {
    if !destino.starts_with("dev-") {
        return false;
    }
    !dev_vivo(
        destino,
        &lanzamientos_de(inbox),
        &procesados_de(inbox),
        &sesion_ocupada,
        &|pid| recibo_terminal(inbox, pid),
    )
}
/// Terminal receipt of `pid`: the single-reader document (`mostrar_recibos`,
/// table first, live then archived file for gap ids) in a terminal state.
/// The state predicate is the union of the canonical finals (`es_final`:
/// `closed`/`discarded` in both spellings) with the legacy queue predicate
/// (`es_terminal`: `cerrado`, `verified`, `finished`, …); the new
/// `closed`/`discarded` spellings count as terminal too.
pub fn recibo_terminal(inbox: &Path, pid: &str) -> bool {
    crate::receipt_base::show(inbox, pid).is_some_and(|doc| {
        doc.get("status")
            .and_then(Value::as_str)
            .is_some_and(|estado| relay_log::consultas::es_final(estado) || es_terminal(estado))
    })
}

/// The CLI chokepoint: roles, sessions and live devs; the rest never writes.
/// `inbox` is the resolved mailbox folder. A corrupt registry refuses;
/// a missing one frees the historic mailboxes.
pub fn validar_para_envio(inbox: &Path, destino: &str) -> Result<(), String> {
    use crate::avisos_real;
    use relay_config::roles::{BUZON_TECNICO_HISTORICO, PO_POR_DEFECTO};
    if SISTEMA.contains(&destino) {
        let po =
            avisos_real::buzon_de_rol(inbox, "po").unwrap_or_else(|| PO_POR_DEFECTO.to_string());
        return Err(format!(
            "{destino} es un remitente de sistema y no recibe mensajes; \
             escribe a {po} (sin sesión registrada ni rol válido)"
        ));
    }
    if destino.starts_with("dev-") {
        return if dev_terminado(inbox, destino) {
            Err("dev terminado: usa relay inbox lanzar".to_string())
        } else {
            Ok(())
        };
    }
    let registros = registro(inbox)?;
    let po = avisos_real::buzon_de_rol(inbox, "po").unwrap_or_else(|| PO_POR_DEFECTO.to_string());
    let tecnica = avisos_real::buzon_de_rol(inbox, "tecnica")
        .unwrap_or_else(|| BUZON_TECNICO_HISTORICO.to_string());
    let validos = nombres_validos(&po, &tecnica, &avisos_real::asistente(inbox), &registros);
    if destino.starts_with("PM-") || validos.contains(destino) {
        return Ok(());
    }
    // Without a registry no own mailbox can be told apart from a ghost.
    if registros.is_empty() && !alias_de_rol(destino, &po) {
        return Ok(());
    }
    Err(error(destino, &validos))
}

/// Whether a reply can be written to `nombre`'s mailbox: a valid mailbox
/// name that is not a system sender (see
/// [`super::destinatario::tiene_buzon_posible`]).
#[must_use]
pub fn tiene_buzon_posible(nombre: &str) -> bool {
    buzon_posible(nombre, SISTEMA.contains(&nombre))
}

/// [`validar_para_envio`] with the `--re` exception
/// (RESPONDER-REMITENTE-SIN-SESION): a reply naming (`quien`, `id`) of an
/// open obligation whose sender is `destino` is accepted even when
/// `destino` has no registered session, as long as a reply can be written
/// to its mailbox. Fail-closed otherwise: the refusal is the one
/// [`validar_para_envio`] gave today (no session, system sender, a
/// terminated dev — the caller still closes those without delivering);
/// without `--re`, or with an id that names no such obligation, nothing
/// changes.
pub fn validar_para_envio_con_re(
    inbox: &Path,
    destino: &str,
    respuesta_re: Option<(&str, &str)>,
) -> Result<(), String> {
    match validar_para_envio(inbox, destino) {
        Ok(()) => Ok(()),
        Err(e) => {
            let Some((quien, id)) = respuesta_re else {
                return Err(e);
            };
            if destino.starts_with("dev-") || !tiene_buzon_posible(destino) {
                return Err(e);
            }
            let Some(base) = relay_log::connect_if_present(&relay_log::ruta_db(inbox)) else {
                return Err(e);
            };
            match relay_log::compromiso::obtener(&base, quien, id) {
                Ok(Some(fila)) if fila.de == destino => Ok(()),
                _ => Err(e),
            }
        }
    }
}
