//! ESTADO-ESCALADO: un Motivo que nadie mueve por más de un plazo escala una vez.
//!
//! La pasada del tablero (`drenar::pasar`) ya evalúa `relay lanzables` para
//! `espera_ajena`, así que esto no consulta nada nuevo: guarda una ficha por
//! ticket en el estado residual (`estado_residual`, FUENTE-UNICA-S9) con el
//! motivo visto y desde cuándo, y vencido el plazo registra
//! `Escalated{UnclassifiedFailure}` sobre el pedido estacionable del ticket
//! (ESTADO-ESCALADO: la máquina solo lo acepta desde `PrAbierta`, `Devuelto`
//! o `Caido`). La ficha es el «una vez»: tras escalar queda marcada, un motivo
//! distinto empieza un plazo nuevo, y el ticket que deja de estar trabado
//! borra la suya.

#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::path::Path;

use rusqlite::Connection;

use relay_core::estado::{EscalationClass, Estado};
use relay_core::evento::{Actor, Evento, Instante};
use relay_core::ids::PedidoId;

use crate::drenar::BoardRow;

/// Prefix of the residual row that keeps one ticket's motive.
pub const PREFIJO: &str = "motivo:";

/// What one ticket's motive is, since when, and whether it already escalated.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Ficha {
    /// Motive text last seen.
    pub motivo: String,
    /// Epoch second it was first seen with this motive.
    pub desde: i64,
    /// Whether the escalation was already registered for it.
    pub escalado: bool,
}

/// Whether this row's motive is one nobody moves: not a wait someone else
/// owns (`BoardRow::waiting`), not an attempt in flight and not the
/// machine's quota (its own cap or the fair share over other projects).
#[must_use]
pub fn nadie_lo_mueve(row: &BoardRow) -> bool {
    let Some(motivo) = row.motivo.as_deref() else {
        return false;
    };
    !row.waiting
        && !motivo.starts_with("pedido abierto: ")
        && !motivo.starts_with("sin cupo")
        && !motivo.starts_with("parte justa")
}

/// The card `motivo` leaves at `ahora`: the same motive keeps its start, a
/// different one starts over.
#[must_use]
pub fn ficha(previa: Option<&Ficha>, motivo: &str, ahora: i64) -> Ficha {
    match previa {
        Some(p) if p.motivo == motivo => p.clone(),
        _ => Ficha {
            motivo: motivo.to_string(),
            desde: ahora,
            escalado: false,
        },
    }
}

/// One pass: keeps a card per ticket whose motive nobody moves and registers
/// `Escalated{UnclassifiedFailure}` once the term ran out. Returns one line
/// per registered escalation (or per row that could not be written).
pub fn pasar(
    base: &Connection,
    raiz: &Path,
    filas: &[BoardRow],
    ahora: i64,
    plazo: i64,
) -> Vec<String> {
    let previas = relay_log::estado::con_prefijo(raiz, PREFIJO);
    let mut vistas = BTreeSet::new();
    let mut lineas = Vec::new();
    for row in filas.iter().filter(|r| nadie_lo_mueve(r)) {
        let motivo = row.motivo.as_deref().unwrap_or_default();
        vistas.insert(row.ticket.clone());
        let clave = format!("{PREFIJO}{}", row.ticket);
        let previa: Option<Ficha> = previas
            .get(&clave)
            .and_then(|datos| serde_json::from_str(datos).ok());
        let mut nueva = ficha(previa.as_ref(), motivo, ahora);
        if !nueva.escalado && ahora.saturating_sub(nueva.desde) >= plazo {
            if let Some(id) = estacionable(base, &row.ticket) {
                match registrar_escalado(raiz, &id, motivo, ahora) {
                    Ok(()) => {
                        nueva.escalado = true;
                        lineas.push(format!("motivo: {} escalado ({motivo})", row.ticket));
                    }
                    Err(e) => lineas.push(format!("motivo: {} sin escalar: {e}", row.ticket)),
                }
            }
        }
        if previa.as_ref() != Some(&nueva) {
            let datos = serde_json::to_string(&nueva).unwrap_or_default();
            let ts = relay_core::tiempo::instante_de(ahora as f64);
            if let Err(e) = relay_log::estado::registrar(base, &clave, &datos, &ts) {
                lineas.push(format!("motivo: {clave}: {e}"));
            }
        }
    }
    for clave in previas.keys() {
        let ticket = clave.strip_prefix(PREFIJO).unwrap_or_default();
        if !vistas.contains(ticket) {
            let _ = relay_log::estado::borrar(raiz, clave);
        }
    }
    lineas
}

/// The ticket's order the machine can park: `PrAbierta`, `Devuelto` or
/// `Caido` (the only states `Escalated` enters from), newest first.
fn estacionable(base: &Connection, ticket: &str) -> Option<PedidoId> {
    let mut consulta = base
        .prepare(
            "SELECT id FROM pedidos
              WHERE substr(id, 1, length(?1) + 2) = ?1 || '--'
                 OR json_extract(datos, '$.ticket') = ?1
              ORDER BY ts DESC, id DESC",
        )
        .ok()?;
    let ids: Vec<String> = consulta
        .query_map([ticket], |fila| fila.get(0))
        .ok()?
        .filter_map(Result::ok)
        .collect();
    drop(consulta);
    for texto in ids {
        let Ok(id) = PedidoId::nuevo(texto) else {
            continue;
        };
        let Ok(Some(pedido)) = relay_log::proyeccion::leer(base, &id) else {
            continue;
        };
        if matches!(
            pedido.estado(),
            Estado::PrAbierta { .. } | Estado::Devuelto | Estado::Caido
        ) {
            return Some(id);
        }
    }
    None
}

/// Registers the park event on `id`: the single writer applies the machine
/// and queues the `Escalated` notice the drain turns into the supervisor's
/// commitment.
fn registrar_escalado(raiz: &Path, id: &PedidoId, motivo: &str, ahora: i64) -> Result<(), String> {
    let mut base = relay_log::conectar(&relay_log::ruta_db(raiz)).map_err(|e| e.to_string())?;
    let evento = Evento::Escalated {
        pedido: id.clone(),
        class: EscalationClass::UnclassifiedFailure,
        detail: motivo.to_string(),
        actor: Actor::nuevo("motor").map_err(|e| e.to_string())?,
        en: Instante::nuevo(relay_core::tiempo::instante_de(ahora as f64))
            .map_err(|e| e.to_string())?,
    };
    relay_log::registrar(&mut base, &evento, "motor-motivo-vencido", None)
        .map_err(|e| e.to_string())?;
    Ok(())
}
