//! Typed command events (CONS-MAQUINA, ex EVENTOS-T1b): the merge queue,
//! the close of a forge merge and the merge gate record their own step
//! through `relay_log::registrar` for every order of the PR. An order
//! without a stored projection is a legacy order: it is seeded from its
//! receipt through the history importer (`importar_recibo`, the only place
//! the shortest-path derivation with its fill-in values still lives), never
//! through the live one-transition write; a step the table refuses is an
//! error and writes nothing (fail-closed). The signature is not recorded
//! here: it is the PO's own act (`aprobar`).

use relay_core::estado::Estado;
use relay_core::evento::{Actor, Evento, Instante};
use relay_core::ids::{PedidoId, Sha};
use relay_request::recibos;
use std::path::Path;

/// Records `EncoladaMerge` for every order of PR `pr`: the queue step a
/// merge stands on. The signature is its own act (`aprobar`, which records
/// the real signer); the queue never records one.
pub fn registrar_encolada(root: &Path, pr: u64, actor: &str, en: &str) -> Result<usize, String> {
    registrar_encolada_pedidos(root, &recibos::pedidos_de_pr(root, pr), actor, en)
}

/// The shared walk over an explicit order list: one `EncoladaMerge` per
/// order, nothing else.
fn registrar_encolada_pedidos(
    root: &Path,
    pedidos: &[String],
    actor: &str,
    en: &str,
) -> Result<usize, String> {
    registrar_pedidos(root, pedidos, actor, en, |pedido, actor, en| {
        Evento::EncoladaMerge { pedido, actor, en }
    })
}

/// Records `Mergeada` for each listed order that lacks it, after the queue
/// step (`EncoladaMerge`, the shared walk above) for the ones still outside
/// it: the close of a forge-merged PR whose head was rebased owes the
/// machine that step before `Cerrado`, and an order already `Mergeada`
/// records nothing. No signature is ever rebuilt: the forge merge is not a
/// PO act, and a `Firmada` without a real signer is exactly what this
/// ticket separates.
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
        registrar_encolada_pedidos(root, pedidos, actor, en)?;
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
    // merged) went through the queue step; a second `EncoladaMerge` over it
    // adds nothing, so only `Mergeada` is owed. Earlier orders still owe the
    // queue step.
    let en_cola = |id: &String| {
        let Ok(pid) = PedidoId::nuevo(id.clone()) else {
            return false;
        };
        matches!(
            relay_log::proyeccion::leer(&base, &pid),
            Ok(Some(p)) if matches!(p.estado(), Estado::EnColaMerge | Estado::Mergeado)
        )
    };
    let previos: Vec<String> = faltan.iter().filter(|id| !en_cola(id)).cloned().collect();
    // Nobody signed this head: the forge merged it with no signature
    // (#1672, #1685, #1679). The queue step is recorded so the machine can
    // take `Mergeada`; no fake signature passes as a real one.
    if !previos.is_empty() {
        alinear_head_de_pr(root, &base, &previos, head, actor, en)?;
        registrar_encolada_pedidos(root, &previos, actor, en)?;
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
/// `EncoladaMerge` that follows is the queue step of the merged head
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
            Estado::PrAbierta { head: h, .. } | Estado::Firmada { head: h } => h.clone(),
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
