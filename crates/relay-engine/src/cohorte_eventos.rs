//! Typed command events (CONS-MAQUINA, ex EVENTOS-T1b): `aprobar`,
//! `encolar_merge` and the merge gate record their own step through
//! `relay_log::registrar` for every order of the PR. An order without a
//! stored projection is a legacy order: it is seeded from its receipt
//! through the history importer (`importar_recibo`, the only place the
//! shortest-path derivation with its fill-in values still lives), never
//! through the live one-transition write; a step the table refuses is an
//! error and writes nothing (fail-closed).

use relay_core::estado::Estado;
use relay_core::evento::{Actor, Evento, Instante};
use relay_core::ids::{PedidoId, Sha};
use relay_request::recibos;
use std::path::Path;

/// Records `Firmada{head}` for every order of PR `pr` not yet covered over
/// `head`, then `EncoladaMerge` for all of them: the typed walk a merge
/// stands on (`encolar_merge`, and a manual `fusionar` over a judged head).
/// `aprobar` may have recorded the signature first; never stack a second
/// event for a covered order. `nota` binds the signature to its provenance
/// (None for a real signature); without a stored projection this is a no-op
/// through [`registrar_pedidos`].
pub fn registrar_firmada_y_encolada(
    root: &Path,
    pr: u64,
    head: &str,
    actor: &str,
    en: &str,
    nota: Option<&str>,
) -> Result<usize, String> {
    registrar_firmada_y_encolada_pedidos(
        root,
        &recibos::pedidos_de_pr(root, pr),
        head,
        actor,
        en,
        nota,
    )
}

/// The shared walk over an explicit order list: `Firmada{head}` when
/// uncovered, then `EncoladaMerge`.
fn registrar_firmada_y_encolada_pedidos(
    root: &Path,
    pedidos: &[String],
    head: &str,
    actor: &str,
    en: &str,
    nota: Option<&str>,
) -> Result<usize, String> {
    let head_sha = Sha::nuevo(head).map_err(|e| e.to_string())?;
    let nota = nota.map(str::to_string);
    // The order owes `Firmada{head}` by its standing state, not by history:
    // a merge red sends a signed order back to `PrAbierta` while its old
    // `Firmada` over the same head stays in the log (#2018, #1930).
    let sin_firmada: Vec<String> = match relay_log::connect_if_present(&relay_log::ruta_db(root)) {
        Some(base) => pedidos
            .iter()
            .filter(|id| debe_firmada(&base, id, head))
            .cloned()
            .collect(),
        None => pedidos.to_vec(),
    };
    let n = registrar_pedidos(root, &sin_firmada, actor, en, |pedido, actor, en| {
        Evento::Firmada {
            pedido,
            head: head_sha.clone(),
            actor,
            en,
            // Seeded from the approvals file: signer identity is unrecorded.
            harness: None,
            sesion: None,
            nota: nota.clone(),
        }
    })?;
    let m = registrar_pedidos(root, pedidos, actor, en, |pedido, actor, en| {
        Evento::EncoladaMerge { pedido, actor, en }
    })?;
    Ok(n + m)
}

/// Whether `id` still owes `Firmada{head}` before `EncoladaMerge`: an open
/// PR, or a signature over another head. A legacy order without a stored
/// projection falls back to the log (any `Firmada` over `head`).
fn debe_firmada(base: &rusqlite::Connection, id: &str, head: &str) -> bool {
    let proyectada = PedidoId::nuevo(id.to_string())
        .ok()
        .and_then(|pid| relay_log::proyeccion::leer(base, &pid).ok().flatten());
    match proyectada.as_ref().map(|p| p.estado()) {
        Some(Estado::PrAbierta { .. }) => true,
        Some(Estado::Firmada { head: firmado }) => {
            firmado.as_ref().map(|h| h.as_str()) != Some(head)
        }
        Some(_) => false,
        None => !relay_log::firmada_cubre(base, id, head).unwrap_or(false),
    }
}

/// Records `Mergeada` for each listed order that lacks it, walking the
/// same steps `fusionar` records for its merge through the shared walk
/// above (only over the missing ones, with the rebuilt-signature note)
/// then `Mergeada`: the close of a forge-merged PR whose head was rebased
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
        // the full walk before `Mergeada`.
        if pedidos.is_empty() {
            return Ok(0);
        }
        registrar_firmada_y_encolada_pedidos(
            root,
            pedidos,
            head,
            actor,
            en,
            Some("reconstruida por cerrar: merge por forja sin firma del head"),
        )?;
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
    // merged) went through the signature and queue steps; rebuilding a
    // `Firmada` over it is refused by the transition table (`Firmada` is
    // invalid in `EnColaMerge`), so only `Mergeada` is owed. Earlier orders
    // still owe the full walk.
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
    // (#1672, #1685, #1679), so the rebuilt signature says so instead of
    // passing as a real one.
    if !previos.is_empty() {
        alinear_head_de_pr(root, &base, &previos, head, actor, en)?;
        registrar_firmada_y_encolada_pedidos(
            root,
            &previos,
            head,
            actor,
            en,
            Some("reconstruida por cerrar: merge por forja sin firma del head"),
        )?;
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
/// rebuilt `Firmada{head}` that follows binds to the merged head (I3)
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
