//! `relay resolve <inbox> <pedido> approve|return "<motivo>"|discard "<motivo>"`:
//! the supervisor's single exit from an escalated order (ESTADO-ESCALADO).
//!
//! It writes the binding event through the one writer (`relay_log::registrar`),
//! which also closes the escalation's commitment on `pedido:<id>` in the same
//! transaction. `approve` records the `Approved` and then hands the order to
//! the one merge point ([`crate::merge_auto::merge_si_cumple_con`] →
//! `encolar_merge`): the approval never queues a gate row on its own. `return`
//! and `discard` need a motive.

use crate::merge_auto::{merge_si_cumple_con, Auto, Resultado, Veredicto};
use relay_core::entorno::{Entorno, Reloj, Sistema};
use relay_core::estado::{Estado, Pedido};
use relay_core::evento::{Actor, ApprovalSource, Evento, ReturnCause};
use relay_core::ids::{PedidoId, Sha};
use relay_core::GitHub;
use relay_git::arbol::Git;
use serde_json::{json, Value};
use std::path::Path;

/// Applies one supervisor action over the parked order and returns its row.
pub fn resolver(
    inbox: &Path,
    pedido: &str,
    accion: &str,
    motivo: Option<&str>,
    git: &dyn Git,
    forja: &dyn GitHub,
    relay: &Path,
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
    match accion {
        "approve" => {
            let head = head_del_pedido(&actual, &id, &inbox)?;
            let pr = pr_del_pedido(&inbox, &id, &actual);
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
            drop(base);
            // D7: the approval is a fact; the queue is decided by the one
            // merge point. Without a registered PR there is nothing to queue.
            let merge = match pr {
                Some(pr) => {
                    let auto = Auto {
                        root: &inbox,
                        pr,
                        git,
                        forja,
                        relay,
                    };
                    match merge_si_cumple_con(&auto, None, None, Some(id.as_str())) {
                        Ok(Veredicto::Procede(Resultado::Encolado(g))) => {
                            json!({"estado": "merge-encolado", "gate_pedido": g})
                        }
                        Ok(Veredicto::Procede(Resultado::Rechazado(m)))
                        | Ok(Veredicto::Procede(Resultado::Pendiente(m))) => {
                            json!({"estado": "no-encolado", "motivo": m})
                        }
                        Ok(Veredicto::NoProcede(m)) => json!({
                            "estado": "no-encolado",
                            "codigo": m.codigo(),
                            "motivo": m.motivo(),
                            "accion": m.accion(&inbox, None),
                        }),
                        Err(e) => json!({"estado": "error", "motivo": e}),
                    }
                }
                None => json!({
                    "estado": "no-encolado",
                    "motivo": format!("{}: sin PR registrada; nada que encolar", id.as_str()),
                }),
            };
            return Ok(json!({
                "pedido": id.as_str(),
                "accion": accion,
                "estado": estado_actual(&inbox, &id),
                "merge": merge,
            }));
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
            registrar(&mut base, &evento)?;
            // REWORK-POR-MOTOR: the supervisor's return is the input of the
            // motor's rework (round 1–2 relaunches, the third escalates).
            drop(base);
            if let Err(e) = relay_engine::rework::tras_devuelto(&inbox, id.as_str()) {
                eprintln!("relay resolve: rework no encolado: {e}");
            }
        }
        "discard" => {
            let motivo = motivo_unico(motivo, "discard")?;
            let evento = Evento::Descartado {
                pedido: id.clone(),
                motivo,
                actor,
                en,
            };
            registrar(&mut base, &evento)?;
        }
        otra => {
            return Err(format!(
                "acción desconocida {otra:?} (approve | return | discard)"
            ))
        }
    }
    Ok(json!({
        "pedido": id.as_str(),
        "accion": accion,
        "estado": estado_actual(&inbox, &id),
    }))
}

/// The projected state after the action, as a name.
fn estado_actual(inbox: &Path, id: &PedidoId) -> String {
    relay_log::connect_if_present(&relay_log::ruta_db(inbox))
        .and_then(|base| relay_log::leer(&base, id).ok().flatten())
        .map_or_else(
            || "desconocido".to_string(),
            |p| p.estado().nombre().to_string(),
        )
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
    // One origin per act, like every other writer: a constant origin made
    // every resolve after the first fail on `eventos.origen` UNIQUE. El
    // escritor lo numera dentro de su transacción.
    let origen = relay_log::Origen::numerado(format!("resolve:{}", evento.pedido().as_str()));
    relay_log::registrar(base, evento, origen, None).map_err(|e| e.to_string())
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

/// PR the parked order belongs to: the receipt's, else the one the
/// projection kept.
fn pr_del_pedido(inbox: &Path, id: &PedidoId, p: &Pedido) -> Option<u64> {
    let del_recibo =
        relay_log::receipt_at(inbox, id.as_str()).and_then(|r| r.get("pr").and_then(Value::as_u64));
    let del_estado = match p.estado() {
        Estado::PrAbierta { pr: Some(n), .. } => Some(n.get()),
        _ => None,
    };
    del_recibo.or(del_estado)
}
