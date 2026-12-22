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
            drop(base);
            // The supervisor's return is the motor rework's input. The row
            // reports what it did under `rework`; when no new work is under
            // way the caller gets an Err carrying the same row (the CLI
            // prints it as JSON and exits nonzero), except for an own PR,
            // which has no dev to relaunch and is not an error.
            let siguiente = siguiente_comando(&inbox, &actual, &id);
            let propio = pedido_propio(&inbox, &id);
            let (rework, sin_trabajo) = match relay_engine::rework::tras_devuelto(
                &inbox,
                id.as_str(),
            ) {
                Ok(relay_engine::rework::Obra::Relanzado {
                    intento,
                    prompt,
                    request,
                }) => (
                    json!({
                        "resultado": "relanzado",
                        "intento": intento,
                        "prompt": prompt.display().to_string(),
                        "request": request,
                    }),
                    None,
                ),
                Ok(relay_engine::rework::Obra::Retocado { commit, entregado }) => {
                    let sin = (entregado != 0).then(|| {
                            format!(
                                "el retoque no se entregó (código {entregado}); sin trabajo nuevo en marcha"
                            )
                        });
                    (
                        json!({
                            "resultado": "retocado",
                            "commit": commit,
                            "entregado": entregado,
                        }),
                        sin,
                    )
                }
                Ok(relay_engine::rework::Obra::Reencolado { gate }) => {
                    (json!({"resultado": "reencolado", "gate": gate}), None)
                }
                Ok(relay_engine::rework::Obra::Escalado) => (
                    json!({"resultado": "escalado"}),
                    Some(motivo_sin_relanche(&actual)),
                ),
                Ok(relay_engine::rework::Obra::Ignorado) => {
                    let texto = if propio {
                        "pedido propio (PR del PO): sin dev que relanzar"
                    } else {
                        "la devolución fue ignorada por el motor; sin trabajo nuevo en marcha"
                    };
                    (
                        json!({"resultado": "ignorado", "motivo": texto, "propio": propio}),
                        (!propio).then(|| texto.to_string()),
                    )
                }
                Err(e) => (json!({"resultado": "error", "motivo": e.clone()}), Some(e)),
            };
            let mut fila = json!({
                "pedido": id.as_str(),
                "accion": accion,
                "estado": estado_actual(&inbox, &id),
                "rework": rework,
            });
            return match sin_trabajo {
                None => Ok(fila),
                Some(motivo) => {
                    if let Some(r) = fila.get_mut("rework") {
                        r["motivo"] = json!(motivo);
                        r["comando_siguiente"] = json!(siguiente);
                    }
                    Err(fila.to_string())
                }
            };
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

/// Why a return left no new work under way, in the words the row reports.
fn motivo_sin_relanche(actual: &Pedido) -> String {
    if actual.fallos() >= relay_core::transicion::TOPE_FALLOS {
        format!(
            "cortacircuito: {} intentos fallidos; no se relanza solo",
            actual.fallos()
        )
    } else {
        "sin convergencia: el pedido volvió a escalar sin un trabajo nuevo en marcha".to_string()
    }
}

/// The manual relaunch that follows a return without new work: the parked
/// order's head over `--retry`. `--prompt <archivo>` and `--causa {...}` are
/// markers the supervisor completes (the cause list is the owner's,
/// [`relay_log::revision_choice_syntax`]): without them `inbox lanzar`
/// refuses the command with its usage and queues nothing.
fn siguiente_comando(inbox: &Path, actual: &Pedido, id: &PedidoId) -> String {
    let sha = head_del_pedido(actual, id, inbox)
        .map_or_else(|_| "<sha>".to_string(), |h| h.as_str().to_string());
    format!(
        "relay inbox lanzar {} --ticket {} --prompt <archivo> --retry {} --causa {}",
        inbox.display(),
        actual.ticket().as_str(),
        sha,
        relay_log::revision_choice_syntax()
    )
}

/// Whether the receipt marks the order as the PO's own (no dev behind it):
/// the boolean `propio` or the mailbox text written today (`"PO"`).
fn pedido_propio(inbox: &Path, id: &PedidoId) -> bool {
    relay_engine::rework::propio_de(relay_log::receipt_at(inbox, id.as_str()).as_ref())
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
