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
    alias_de_rol, error, es_terminal, nombres_validos, registro, Lanzamiento,
};
/// Launch records of `inbox/.lanzar/log`; broken lines are skipped, like Python.
pub fn lanzamientos_de(inbox: &Path) -> Vec<Lanzamiento> {
    let mut salida = Vec::new();
    let texto = std::fs::read_to_string(inbox.join(".lanzar/log")).unwrap_or_default();
    for linea in texto.lines() {
        let linea = linea.trim();
        if linea.is_empty() {
            continue;
        }
        let Ok(valor): Result<Value, _> = serde_json::from_str(linea) else {
            continue;
        };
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

/// Devs the reap already processed (`.aviso-dev`): they never run again.
pub fn procesados_de(inbox: &Path) -> HashSet<String> {
    std::fs::read_to_string(inbox.join(".lanzar/.aviso-dev"))
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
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

/// Raw `status` of the receipt of `pid` (`.delivery`, live or archived);
/// `None` when no readable receipt carries one.
#[must_use]
pub fn estado_recibo(inbox: &Path, pid: &str) -> Option<String> {
    let nombre = format!("{pid}.delivery");
    let mut pila = vec![inbox.join(".lanzar/archivo")];
    if inbox.join(".lanzar").join(&nombre).is_file() {
        pila.push(inbox.join(".lanzar"));
    }
    while let Some(dir) = pila.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entrada in rd.flatten() {
            let camino = entrada.path();
            if camino.is_dir() {
                pila.push(camino);
            } else if camino.file_name().is_some_and(|n| n == nombre.as_str()) {
                if let Some(status) = std::fs::read_to_string(&camino)
                    .ok()
                    .and_then(|texto| serde_json::from_str::<Value>(&texto).ok())
                    .and_then(|v| v.get("status").and_then(Value::as_str).map(str::to_string))
                {
                    return Some(status);
                }
            }
        }
    }
    None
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
/// Terminal receipt of `pid`: any `.delivery` (live or archived) in state.
pub fn recibo_terminal(inbox: &Path, pid: &str) -> bool {
    let nombre = format!("{pid}.delivery");
    let mut pila = vec![inbox.join(".lanzar/archivo")];
    if inbox.join(".lanzar").join(&nombre).is_file() {
        pila.push(inbox.join(".lanzar"));
    }
    while let Some(dir) = pila.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entrada in rd.flatten() {
            let camino = entrada.path();
            if camino.is_dir() {
                pila.push(camino);
            } else if camino.file_name().is_some_and(|n| n == nombre.as_str()) {
                let terminal = std::fs::read_to_string(&camino)
                    .ok()
                    .and_then(|texto| serde_json::from_str::<Value>(&texto).ok())
                    .and_then(|valor| {
                        valor
                            .get("status")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    })
                    .is_some_and(|estado| es_terminal(&estado));
                if terminal {
                    return true;
                }
            }
        }
    }
    false
}

/// The CLI chokepoint: roles, sessions and live devs; the rest never writes.
/// `inbox` is the resolved mailbox folder. A corrupt registry refuses, like
/// Python; a missing one frees the historic mailboxes.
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
            Err("dev terminado: usa inbox.py lanzar".to_string())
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
