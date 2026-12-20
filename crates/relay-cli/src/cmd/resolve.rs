//! `relay resolve <inbox> <pedido> approve|return "<motivo>"|discard "<motivo>"`:
//! the supervisor's single exit from an escalated order (ESTADO-ESCALADO).
//!
//! It writes the binding event through the one writer (`relay_log::registrar`),
//! which also closes the escalation's commitment on `pedido:<id>` in the same
//! transaction. `approve` then moves the order to the merge queue with the
//! existing `EncoladaMerge` transition; `return` and `discard` need a motive.

use relay_core::entorno::{Entorno, Reloj, Sistema};
use relay_core::estado::{Estado, Pedido};
use relay_core::evento::{Actor, ApprovalSource, Evento, ReturnCause};
use relay_core::ids::{PedidoId, Sha};
use serde_json::{json, Value};
use std::path::Path;

fn usage() -> i32 {
    eprintln!(
        "usage: relay resolve <inbox> <pedido> approve | return \"<motivo>\" | discard \"<motivo>\""
    );
    2
}

/// `args` are what follows `resolve`: `main` strips the subcommand.
pub fn run(args: &[String]) -> i32 {
    let mut posiciones: Vec<&str> = Vec::new();
    for arg in args {
        if arg.starts_with('-') {
            return usage();
        }
        posiciones.push(arg);
    }
    let (Some(inbox), Some(pedido), Some(accion)) =
        (posiciones.first(), posiciones.get(1), posiciones.get(2))
    else {
        return usage();
    };
    // The motive may be several words: everything after the action is one.
    let motivo = (posiciones.len() > 3).then(|| posiciones[3..].join(" "));
    match resolver(Path::new(inbox), pedido, accion, motivo.as_deref()) {
        Ok(fila) => {
            println!("{fila}");
            0
        }
        Err(e) => {
            eprintln!("relay resolve: {e}");
            1
        }
    }
}

fn resolver(
    inbox: &Path,
    pedido: &str,
    accion: &str,
    motivo: Option<&str>,
) -> Result<Value, String> {
    let inbox = relay_core::inbox::require_inbox(inbox)?;
    let id = PedidoId::nuevo(pedido).map_err(|e| e.to_string())?;
    let ruta = relay_log::ruta_db(&inbox);
    let mut base = relay_log::conectar(&ruta).map_err(|e| e.to_string())?;
    let actual = relay_log::leer(&base, &id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("{}: sin pedido en {}", id.as_str(), inbox.display()))?;
    if !matches!(actual.estado(), Estado::Escalated { .. }) {
        return Err(format!(
            "{} está {}: resolve solo sale de Escalated",
            id.as_str(),
            actual.estado().nombre()
        ));
    }
    let sistema = Sistema;
    let actor = Actor::nuevo(
        sistema
            .var("RELAY_ACTOR")
            .unwrap_or_else(|| "supervisor".to_string()),
    )?;
    let en = sistema.ahora();
    let ultimo = match accion {
        "approve" => {
            let head = head_del_pedido(&actual, &id, &inbox)?;
            let evento = Evento::Approved {
                pedido: id.clone(),
                head,
                source: ApprovalSource::Supervisor,
                actor: actor.clone(),
                en: en.clone(),
                harness: sistema.var("AGENT_RELAY_HARNESS"),
                sesion: sistema.var("AGENT_RELAY_SESION"),
                nota: motivo.map(str::to_string),
                sin_revisores: None,
            };
            registrar(&mut base, &evento)?;
            let evento = Evento::EncoladaMerge {
                pedido: id.clone(),
                actor,
                en,
            };
            registrar(&mut base, &evento)?
        }
        "return" => {
            let motivo = motivo_unico(motivo, "return")?;
            let evento = Evento::Devuelto {
                pedido: id.clone(),
                motivo,
                actor,
                en,
                cause: Some(ReturnCause::Supervisor),
            };
            let paso = registrar(&mut base, &evento)?;
            // REWORK-POR-MOTOR: the supervisor's return is the input of the
            // motor's rework (round 1–2 relaunches, the third escalates).
            drop(base);
            if let Err(e) = relay_engine::rework::tras_devuelto(&inbox, id.as_str()) {
                eprintln!("relay resolve: rework no encolado: {e}");
            }
            paso
        }
        "discard" => {
            let motivo = motivo_unico(motivo, "discard")?;
            let evento = Evento::Descartado {
                pedido: id.clone(),
                motivo,
                actor,
                en,
            };
            registrar(&mut base, &evento)?
        }
        otra => {
            return Err(format!(
                "acción desconocida {otra:?} (approve | return | discard)"
            ))
        }
    };
    Ok(json!({
        "pedido": id.as_str(),
        "accion": accion,
        "estado": ultimo.nuevo_pedido().estado().nombre(),
    }))
}

fn motivo_unico(motivo: Option<&str>, accion: &str) -> Result<String, String> {
    motivo
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_string)
        .ok_or_else(|| format!("{accion} necesita \"<motivo>\""))
}

fn registrar(
    base: &mut rusqlite::Connection,
    evento: &Evento,
) -> Result<relay_core::Transicion, String> {
    relay_log::registrar(base, evento, "resolve", None).map_err(|e| e.to_string())
}

/// Head the parked order stands on: the receipt's registered head, else the
/// one the projection kept from its PR stage.
fn head_del_pedido(p: &Pedido, id: &PedidoId, inbox: &Path) -> Result<Sha, String> {
    let del_recibo = relay_log::receipt_at(inbox, id.as_str()).and_then(|r| {
        r.get("pr_head")
            .or_else(|| r.get("commit"))
            .and_then(Value::as_str)
            .map(str::to_string)
    });
    let del_estado = match p.estado() {
        Estado::PrAbierta { head: Some(h), .. } | Estado::Approved { head: Some(h) } => {
            Some(h.as_str().to_string())
        }
        _ => None,
    };
    let crudo = del_recibo
        .or(del_estado)
        .ok_or_else(|| format!("{}: sin head registrado (pr_head) para firmar", id.as_str()))?;
    Sha::nuevo(crudo).map_err(|e| e.to_string())
}
