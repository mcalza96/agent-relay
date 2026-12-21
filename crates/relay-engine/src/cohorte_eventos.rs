//! Typed command events (CONS-MAQUINA, ex EVENTOS-T1b): `encolar_merge`,
//! the close of a forge merge and the merge gate record their own step through
//! `relay_log::registrar` for every order of the PR. An order without a
//! stored projection is a legacy order: it is seeded from its receipt
//! through the history importer (`importar_recibo`, the only place the
//! shortest-path derivation with its fill-in values still lives), never
//! through the live one-transition write; a step the table refuses is an
//! error and writes nothing (fail-closed). The signature is not recorded
//! here: it is the PO's own act (`aprobar`).

use relay_core::estado::Estado;
use relay_core::evento::{Actor, ApprovalSource, Evento, Instante};
use relay_core::ids::{PedidoId, Sha};
use relay_request::recibos;
use std::path::Path;

/// Whether order `pedido` already stands queued (or merged) on an approval
/// of `head`: an approval writer (`aprobar`, `revisar ok`) skips it, since
/// the table refuses `Approved` past the queue and the coverage stands.
pub fn aprobada_en_cola(
    base: &rusqlite::Connection,
    pedido: &PedidoId,
    head: &str,
) -> Result<bool, String> {
    let en_cola = relay_log::proyeccion::leer(base, pedido)
        .map_err(|e| e.to_string())?
        .is_some_and(|p| matches!(p.estado(), Estado::EnColaMerge | Estado::Mergeado));
    Ok(en_cola
        && relay_log::aprobada_cubre(base, pedido.as_str(), head).map_err(|e| e.to_string())?)
}

/// The orders of PR `pr` whose stored state refuses `EncoladaMerge`, as
/// `id (state)`: the table decides (only an approved head, or the requeue of
/// a returned one, enters the queue). An order without a stored projection is
/// left to the writer, which seeds it from its receipt first.
pub fn rechazan_encolada(
    root: &Path,
    pr: u64,
    actor: &str,
    en: &str,
) -> Result<Vec<String>, String> {
    let Some(base) = relay_log::connect_if_present(&relay_log::ruta_db(root)) else {
        return Ok(Vec::new());
    };
    let mut fuera = Vec::new();
    for id in recibos::pedidos_de_pr(root, pr) {
        let pid = PedidoId::nuevo(id.as_str()).map_err(|e| e.to_string())?;
        let Some(proyectada) =
            relay_log::proyeccion::leer(&base, &pid).map_err(|e| e.to_string())?
        else {
            continue;
        };
        let evento = Evento::EncoladaMerge {
            pedido: pid,
            actor: Actor::nuevo(actor)?,
            en: Instante::nuevo(en)?,
        };
        if relay_core::transicion::aplicar(&proyectada, &evento).is_err() {
            fuera.push(format!("{id} ({})", proyectada.estado().nombre()));
        }
    }
    Ok(fuera)
}

/// Records, for every order of PR `pr` standing open on `head` without an
/// approval of it, the signature `cubre` proved inherited from another head
/// with the same merged tree (COLA-REUBICA-ARBOL: a re-placed head keeps its
/// signature, no re-signing). The note cites the origin head. An exact-head
/// coverage records nothing: that approval is already the order's own.
pub fn heredar_aprobacion(
    root: &Path,
    pr: u64,
    head: &str,
    cubre: &crate::firma_nativa::Cobertura,
    actor: &str,
    en: &str,
) -> Result<usize, String> {
    if cubre.head == head {
        return Ok(0);
    }
    // The inherited row keeps the source it was given with: an inherited PM
    // or reviewer approval is not the supervisor's.
    let quien = cubre.por.as_deref().unwrap_or(actor);
    let nota = format!(
        "heredada de {}: misma fusión",
        relay_core::texto::corto(&cubre.head)
    );
    aprobar_abiertas(root, pr, head, cubre.source, quien, &nota, en)
}

/// AWAY-ENCOLA-ESTADO: the owner's open away window is the approval of
/// `head` that `relay away merge` queues on, recorded like any other so the
/// orders can enter `EnColaMerge`.
pub fn aprobar_por_ventana(
    root: &Path,
    pr: u64,
    head: &str,
    actor: &str,
    en: &str,
) -> Result<usize, String> {
    aprobar_abiertas(
        root,
        pr,
        head,
        ApprovalSource::Owner,
        actor,
        "ventana away del dueño",
        en,
    )
}

/// Records `Approved` of `head` for every order of PR `pr` standing open on
/// that head; an order already approved, queued or on another head records
/// nothing.
fn aprobar_abiertas(
    root: &Path,
    pr: u64,
    head: &str,
    source: ApprovalSource,
    quien: &str,
    nota: &str,
    en: &str,
) -> Result<usize, String> {
    let Some(base) = relay_log::connect_if_present(&relay_log::ruta_db(root)) else {
        return Ok(0);
    };
    let mut pedidos = Vec::new();
    for id in recibos::pedidos_de_pr(root, pr) {
        let pid = PedidoId::nuevo(id.as_str()).map_err(|e| e.to_string())?;
        let abierta = relay_log::proyeccion::leer(&base, &pid)
            .map_err(|e| e.to_string())?
            .is_some_and(|p| {
                matches!(p.estado(), Estado::PrAbierta { head: Some(h), .. } if h.as_str() == head)
            });
        if abierta {
            pedidos.push(id);
        }
    }
    drop(base);
    let head_sha = Sha::nuevo(head).map_err(|e| e.to_string())?;
    registrar_pedidos(root, &pedidos, quien, en, |pedido, actor, en| {
        Evento::Approved {
            pedido,
            head: head_sha.clone(),
            source,
            actor,
            en,
            harness: None,
            sesion: None,
            nota: Some(nota.to_string()),
            sin_revisores: None,
        }
    })
}

/// The note of the approval a close rebuilds for a forge merge nobody
/// approved on the machine.
const NOTA_RECONSTRUIDA: &str = "reconstruida por cerrar: merge por forja sin firma del head";

/// The close of a forge-merged PR (CIERRE-PR-MERGEADA): the owner merged on
/// the forge, so the orders that never stood approved on `head` record that
/// fact as the owner's `Approved` (with [`NOTA_RECONSTRUIDA`]), then all of
/// them walk `EncoladaMerge`.
fn registrar_merge_por_forja(
    root: &Path,
    pedidos: &[String],
    head: &str,
    actor: &str,
    en: &str,
) -> Result<usize, String> {
    let head_sha = Sha::nuevo(head).map_err(|e| e.to_string())?;
    // The order owes the approval by its standing state, not by history:
    // a merge red sends an approved order back to `PrAbierta` while its old
    // approval over the same head stays in the log (#2018, #1930).
    let sin_aprobar: Vec<String> = match relay_log::connect_if_present(&relay_log::ruta_db(root)) {
        Some(base) => pedidos
            .iter()
            .filter(|id| debe_aprobacion(&base, id, head))
            .cloned()
            .collect(),
        None => pedidos.to_vec(),
    };
    let n = registrar_pedidos(root, &sin_aprobar, actor, en, |pedido, actor, en| {
        Evento::Approved {
            pedido,
            head: head_sha.clone(),
            source: ApprovalSource::Owner,
            actor,
            en,
            harness: None,
            sesion: None,
            nota: Some(NOTA_RECONSTRUIDA.to_string()),
            sin_revisores: None,
        }
    })?;
    let m = registrar_pedidos(root, pedidos, actor, en, |pedido, actor, en| {
        Evento::EncoladaMerge { pedido, actor, en }
    })?;
    Ok(n + m)
}

/// Whether `id` still owes an approval of `head` before `EncoladaMerge`: an
/// open PR, or an approval of another head. A legacy order without a stored
/// projection falls back to the log (any approval over `head`).
fn debe_aprobacion(base: &rusqlite::Connection, id: &str, head: &str) -> bool {
    let proyectada = PedidoId::nuevo(id.to_string())
        .ok()
        .and_then(|pid| relay_log::proyeccion::leer(base, &pid).ok().flatten());
    match proyectada.as_ref().map(|p| p.estado()) {
        Some(Estado::PrAbierta { .. }) => true,
        Some(Estado::Approved { head: aprobado }) => {
            aprobado.as_ref().map(|h| h.as_str()) != Some(head)
        }
        Some(_) => false,
        None => !relay_log::aprobada_cubre(base, id, head).unwrap_or(false),
    }
}

/// Records `Mergeada` for each listed order that lacks it, after the walk
/// of [`registrar_merge_por_forja`] (only over the missing ones): the close of a forge-merged PR whose head was rebased
/// owes the machine that step before `Cerrado`, and an order already
/// `Mergeada` records nothing.
pub fn registrar_mergeada_si_falta(
    root: &Path,
    pedidos: &[String],
    head: &str,
    actor: &str,
    en: &str,
) -> Result<usize, String> {
    let Some(base) = relay_log::connect_if_present(&relay_log::ruta_db(root)) else {
        // No event base: no projection stands anywhere, so every order owes
        // the queue step before `Mergeada`.
        if pedidos.is_empty() {
            return Ok(0);
        }
        registrar_merge_por_forja(root, pedidos, head, actor, en)?;
        return registrar_pedidos(root, pedidos, actor, en, |pedido, actor, en| {
            Evento::Mergeada {
                pedido,
                actor,
                en,
                nota: None,
            }
        });
    };
    let faltan: Vec<String> = pedidos
        .iter()
        .filter(|id| !relay_log::mergeada_registrada(&base, id).unwrap_or(false))
        .cloned()
        .collect();
    if faltan.is_empty() {
        return Ok(0);
    }
    // CIERRE-PR-MERGEADA: an order already standing in the merge queue (or
    // merged) went through the approval and queue steps; rebuilding an
    // `Approved` over it is refused by the transition table (`Approved` is
    // invalid in `EnColaMerge`), so only `Mergeada` is owed. A `Devuelto`
    // order whose head reached main takes `Mergeada` straight too (the table
    // allows it as the repair; `Approved` is refused there). Earlier orders
    // still owe the full walk.
    let solo_mergeada = |id: &String| {
        let Ok(pid) = PedidoId::nuevo(id.clone()) else {
            return false;
        };
        matches!(
            relay_log::proyeccion::leer(&base, &pid),
            Ok(Some(p)) if matches!(
                p.estado(),
                Estado::EnColaMerge | Estado::Mergeado | Estado::Devuelto
            )
        )
    };
    let previos: Vec<String> = faltan
        .iter()
        .filter(|id| !solo_mergeada(id))
        .cloned()
        .collect();
    // Nobody approved this head on the machine: the forge merged it
    // (#1672, #1685, #1679), so the rebuilt approval says so instead of
    // passing as a decision taken here.
    if !previos.is_empty() {
        alinear_head_de_pr(root, &base, &previos, head, actor, en)?;
        registrar_merge_por_forja(root, &previos, head, actor, en)?;
    }
    registrar_pedidos(root, &faltan, actor, en, |pedido, actor, en| {
        Evento::Mergeada {
            pedido,
            actor,
            en,
            nota: None,
        }
    })
}

/// The forge merged a head the machine never saw: the PR moved past its
/// last `PrAbierta` (a re-place pushed after the record, #1672). Records
/// `PrAbierta{pr, head}` for every order whose projection stands on that PR
/// with another head, the same head-change step the motor records, so the
/// rebuilt `Approved{head}` that follows binds to the merged head (I3)
/// instead of being refused on every reconcile pass.
fn alinear_head_de_pr(
    root: &Path,
    base: &rusqlite::Connection,
    pedidos: &[String],
    head: &str,
    actor: &str,
    en: &str,
) -> Result<usize, String> {
    let head_sha = Sha::nuevo(head).map_err(|e| e.to_string())?;
    let mut por_pr: Vec<(String, relay_core::ids::NumeroPr)> = Vec::new();
    for id in pedidos {
        let Ok(pid) = PedidoId::nuevo(id.clone()) else {
            continue;
        };
        let Ok(Some(p)) = relay_log::proyeccion::leer(base, &pid) else {
            continue;
        };
        let visto = match p.estado() {
            Estado::PrAbierta { head: h, .. } | Estado::Approved { head: h } => h.clone(),
            _ => continue,
        };
        if let (Some(pr), Some(visto)) = (p.pr(), visto) {
            if visto != head_sha {
                por_pr.push((id.clone(), pr));
            }
        }
    }
    let mut n = 0;
    for (id, pr) in por_pr {
        n += registrar_pedidos(root, &[id], actor, en, |pedido, actor, en| {
            Evento::PrAbierta {
                pedido,
                pr,
                head: head_sha.clone(),
                actor,
                en,
            }
        })?;
    }
    Ok(n)
}

/// Builds and records one event per order of PR `pr`; a step the table
/// refuses for an order is returned as an error.
/// A gate verdict at `head` for the PR's orders. An order whose PR moved
/// to another head is skipped: the verdict of a gate still running on the
/// old head must not walk it (2026-12-17, #1930: the red verdict on the
/// old head sent the order back and the green one on the new head was
/// then refused, `GateTerminado` in `PrAbierta`).
pub fn registrar_veredicto(
    root: &Path,
    pedidos: &[String],
    head: &Sha,
    verde: bool,
    en: &str,
) -> Result<usize, String> {
    let vigentes: Vec<String> = match relay_log::connect_if_present(&relay_log::ruta_db(root)) {
        Some(base) => pedidos
            .iter()
            .filter(|id| match relay_log::head_vigente(&base, id) {
                Ok(Some(h)) => h == head.as_str(),
                _ => true,
            })
            .cloned()
            .collect(),
        None => pedidos.to_vec(),
    };
    registrar_pedidos(root, &vigentes, "gate-cola", en, |pedido, actor, en| {
        Evento::GateTerminado {
            pedido,
            head: head.clone(),
            verde,
            actor,
            en,
        }
    })
}

pub fn registrar(
    root: &Path,
    pr: u64,
    actor: &str,
    en: &str,
    hecho: impl Fn(PedidoId, Actor, Instante) -> Evento,
) -> Result<usize, String> {
    registrar_pedidos(root, &recibos::pedidos_de_pr(root, pr), actor, en, hecho)
}

/// Builds and records one event per listed order; a step the table
/// refuses for an order is returned as an error.
pub fn registrar_pedidos(
    root: &Path,
    pedidos: &[String],
    actor: &str,
    en: &str,
    hecho: impl Fn(PedidoId, Actor, Instante) -> Evento,
) -> Result<usize, String> {
    let ruta = relay_log::ruta_db(root);
    if pedidos.is_empty() || !ruta.is_file() {
        return Ok(0);
    }
    let mut registrados = 0;
    let mut base = relay_log::conectar(&ruta).map_err(|e| e.to_string())?;
    for id in pedidos {
        let pid = PedidoId::nuevo(id.as_str()).map_err(|e| e.to_string())?;
        let evento = hecho(pid.clone(), Actor::nuevo(actor)?, Instante::nuevo(en)?);
        // `origen` is UNIQUE in `eventos`: number every write.
        let mut n = relay_log::consultas::next_event_id(&base).unwrap_or(1);
        match relay_log::registrar(&mut base, &evento, &format!("evento/{id}#{n}"), None) {
            Ok(_) => registrados += 1,
            Err(relay_log::Error::SinBase(_)) => {
                // No projection yet: seed it from the receipt, then record.
                let doc = crate::receipt_base::show(root, id.as_str())
                    .ok_or_else(|| format!("{id}: sin recibo"))?;
                n += 1;
                relay_log::importar_recibo(
                    &mut base,
                    root,
                    &pid,
                    &doc,
                    en,
                    actor,
                    &format!("evento/{id}#{n}"),
                )
                .map_err(|e| format!("{id}: {e}"))?;
                n += 1;
                relay_log::registrar(&mut base, &evento, &format!("evento/{id}#{n}"), None)
                    .map_err(|e| format!("{id}: {e}"))?;
                registrados += 1;
            }
            Err(e) => return Err(format!("{id}: {e}")),
        }
    }
    Ok(registrados)
}
