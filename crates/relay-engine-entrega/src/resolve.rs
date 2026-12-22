//! `relay resolve <inbox> <pedido> approve|return "<motivo>"|discard "<motivo>"`:
//! the supervisor's single exit from an escalated order (ESTADO-ESCALADO).
//!
//! It writes the binding event through the one writer (`relay_log::registrar`),
//! which also closes the escalation's commitment on `pedido:<id>` in the same
//! transaction. `approve` records the `Approved` and then hands the order to
//! the one merge point ([`crate::merge_auto::merge_si_cumple_con`] →
//! `encolar_merge`): the approval never queues a gate row on its own. It
//! demands what `aprobar` does, a `po` or `tecnica` mailbox, and its
//! registered session. `return` and `discard` need a motive.

use crate::aprobar::identidad;
use crate::merge_auto::{merge_si_cumple_con, Auto, Resultado, Veredicto};
use relay_core::entorno::{Entorno, Reloj, Sistema};
use relay_core::estado::{Estado, Pedido};
use relay_core::evento::{Actor, ApprovalSource, Evento, ReturnCause};
use relay_core::ids::{NumeroPr, PedidoId, Sha};
use relay_core::GitHub;
use relay_engine_base::firmante::{sesion_registrada, Firmante};
use relay_git::arbol::Git;
use relay_request::recibo_escritor::{actualizar, Cambio};
use serde_json::{json, Value};
use std::path::Path;

/// One `relay resolve` call.
pub struct Resolucion<'a> {
    pub pedido: &'a str,
    pub accion: &'a str,
    pub motivo: Option<&'a str>,
    /// `AGENT_RELAY_BUZON` of the calling process; only `approve` reads it.
    pub buzon: &'a str,
    /// The inbox root, and who can sign in it.
    pub firmante: &'a Firmante<'a>,
    pub git: &'a dyn Git,
    pub forja: &'a dyn GitHub,
    pub relay: &'a Path,
}

/// Applies one supervisor action over the parked order and returns its row.
pub fn resolver(r: &Resolucion) -> Result<Value, String> {
    let (accion, motivo) = (r.accion, r.motivo);
    let inbox = r.firmante.root;
    let id = PedidoId::nuevo(r.pedido).map_err(|e| e.to_string())?;
    let ruta = relay_log::ruta_db(inbox);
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
    let actor = || {
        Actor::nuevo(
            Sistema
                .var("RELAY_ACTOR")
                .unwrap_or_else(|| "supervisor".to_string()),
        )
    };
    let en = Sistema.ahora();
    match accion {
        "approve" => {
            let (rol, harness, sesion) = quien_aprueba(r)?;
            let registrada =
                relay_log::registered_pr_at(inbox, id.as_str()).map_err(|e| e.to_string())?;
            let (Some(pr), Some(head)) = (registrada.pr, registrada.head) else {
                return Err(format!(
                    "{}: no registered PR and head to approve",
                    id.as_str()
                ));
            };
            let evento = Evento::Approved {
                pedido: id.clone(),
                head: head.clone(),
                source: ApprovalSource::Supervisor,
                actor: Actor::nuevo(rol)?,
                en,
                harness: Some(harness),
                sesion: Some(sesion),
                nota: motivo.map(str::to_string),
                sin_revisores: None,
            };
            registrar(&mut base, &evento)?;
            drop(base);
            // D7: the approval is a fact; the queue is decided by the one
            // merge point.
            let auto = Auto {
                root: inbox,
                pr: pr.get(),
                git: r.git,
                forja: r.forja,
                relay: r.relay,
            };
            let merge = match restate_receipt(inbox, &id, pr, &head)
                .and_then(|()| merge_si_cumple_con(&auto, None, None, Some(id.as_str())))
            {
                Ok(Veredicto::Procede(Resultado::Encolado(g))) => {
                    json!({"estado": "merge-encolado", "gate_pedido": g})
                }
                Ok(Veredicto::Procede(Resultado::Rechazado(m) | Resultado::Pendiente(m))) => {
                    json!({"estado": "no-encolado", "motivo": m})
                }
                Ok(Veredicto::NoProcede(m)) => json!({
                    "estado": "no-encolado",
                    "codigo": m.codigo(),
                    "motivo": m.motivo(),
                    "accion": m.accion(inbox, None),
                }),
                Err(e) => json!({"estado": "error", "motivo": e}),
            };
            return Ok(json!({
                "pedido": id.as_str(),
                "accion": accion,
                "pr": pr,
                "head": head,
                "estado": estado_actual(inbox, &id),
                "merge": merge,
            }));
        }
        "return" => {
            let motivo = motivo_unico(motivo, "return")?;
            let evento = Evento::Devuelto {
                pedido: id.clone(),
                motivo,
                actor: actor()?,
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
            let siguiente = siguiente_comando(inbox, &actual, &id);
            let propio = pedido_propio(inbox, &id);
            let (rework, sin_trabajo) =
                match relay_engine::rework::tras_devuelto(inbox, id.as_str()) {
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
                "estado": estado_actual(inbox, &id),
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
                actor: actor()?,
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
        "estado": estado_actual(inbox, &id),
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
    let sha = relay_log::registered_pr_at(inbox, id.as_str())
        .ok()
        .and_then(|r| r.head)
        .map_or_else(|| "<sha>".to_string(), |h| h.as_str().to_string());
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

/// Role, harness and session of who approves: the mailbox check of
/// [`crate::aprobar::aprobar`], with the session required.
fn quien_aprueba(r: &Resolucion) -> Result<(String, String, String), String> {
    let roles = identidad(r.firmante.root, r.buzon)?;
    let (harness, sesion) = sesion_registrada(r.firmante, r.buzon)?.ok_or_else(|| {
        format!(
            "mailbox {} has no registered session in {}; nothing was approved",
            r.buzon,
            r.firmante.root.join(".pm-sessions.json").display()
        )
    })?;
    let rol = roles.into_iter().next().unwrap_or_default();
    Ok((rol, harness, sesion))
}

/// The merge queue finds a PR's orders by their delivered receipts, and a
/// relaunched order's rebuilt receipt lost its PR: restates the approved one.
fn restate_receipt(inbox: &Path, id: &PedidoId, pr: NumeroPr, head: &Sha) -> Result<(), String> {
    let recibo = relay_log::receipt_at(inbox, id.as_str()).unwrap_or_default();
    if recibo["status"] == "delivered"
        && recibo["pr"] == pr.get()
        && recibo["pr_head"] == head.as_str()
    {
        return Ok(());
    }
    let mut cambio = Cambio {
        a: Some("delivered".to_string()),
        ..Cambio::default()
    };
    cambio.datos.insert("pr".into(), json!(pr));
    cambio.datos.insert("pr_head".into(), json!(head));
    if recibo["commit"].is_null() {
        cambio.datos.insert("commit".into(), json!(head));
    }
    actualizar(inbox, id.as_str(), &cambio, "resolve").map(|_| ())
}
