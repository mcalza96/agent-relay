//! PR stage of the transition table: open, approve, queue, merge and the
//! merge gate's verdict (MD-7). Split from `transicion.rs` by size.

use super::{con_pr, mover, Rechazo, Transicion};
use crate::efecto::Efecto;
use crate::estado::{Estado, Pedido};
use crate::ids::{NumeroPr, Sha};

/// Opens (or re-points) the PR at `head`. A head other than the one the
/// order already stood on asks for its reviewer round (RONDA-POR-HEAD);
/// restating the same head asks for nothing, even if that round fell.
/// States that carry no head (`EnRevision`, `EnColaMerge`, `Devuelto`)
/// count as a new head: the receipt write only reaches here from the queue
/// with a head other than the signed one (COLA-HEAD-NUEVO), and from a
/// return only through `reubicar`, which moves the head.
pub(super) fn abrir_pr(p: &Pedido, pr: NumeroPr, head: &Sha) -> Result<Transicion, Rechazo> {
    let mut base = p.clone();
    con_pr(&mut base, pr)?;
    let previo = match p.estado() {
        Estado::PrAbierta { head, .. } | Estado::Approved { head } => head.as_ref(),
        _ => None,
    };
    let efectos = if previo == Some(head) {
        vec![]
    } else {
        vec![Efecto::LaunchReviewers { head: head.clone() }]
    };
    let aprobado = base.aprobado() == Some(head);
    base.fijar_aprobado(None);
    let hasta = if aprobado {
        Estado::Approved {
            head: Some(head.clone()),
        }
    } else {
        Estado::PrAbierta {
            pr: Some(pr),
            head: Some(head.clone()),
        }
    };
    Ok(mover(&base, hasta, efectos))
}

/// EVENTO-APROBADA: an approval of the delivered head before the PR is
/// registered. The state does not move (the gate and the PR registration
/// still follow); the order keeps the head, and `abrir_pr` on that same
/// head lands in `Approved`. A later approval replaces an earlier one.
pub(super) fn aprobar_antes_de_pr(p: &Pedido, head: &Sha) -> Result<Transicion, Rechazo> {
    let mut nuevo = p.clone();
    nuevo.fijar_aprobado(Some(head.clone()));
    Ok(Transicion::nueva(nuevo, vec![]))
}

pub(super) fn aprobar(p: &Pedido, head: &Sha) -> Result<Transicion, Rechazo> {
    if p.pr().is_none() {
        return Err(Rechazo::PrSinRegistrar);
    }
    match p.estado() {
        Estado::Approved { head: Some(h) } if h == head => Ok(mover(
            p,
            Estado::Approved {
                head: Some(head.clone()),
            },
            vec![],
        )),
        Estado::PrAbierta { head: Some(h), .. } | Estado::Approved { head: Some(h) }
            if h != head =>
        {
            Err(Rechazo::HeadDistinto)
        }
        Estado::PrAbierta { .. } | Estado::Approved { .. } => Ok(mover(
            p,
            Estado::Approved {
                head: Some(head.clone()),
            },
            vec![],
        )),
        _ => Err(Rechazo::HeadDistinto),
    }
}

/// ESTADO-ESCALADO: the supervisor's `relay resolve ... approve` signs the
/// head the parked order stands on. The escalation carries no head, so the
/// supervisor supplies it; the PR must already be registered.
pub(super) fn aprobar_escalado(p: &Pedido, head: &Sha) -> Result<Transicion, Rechazo> {
    if p.pr().is_none() {
        return Err(Rechazo::PrSinRegistrar);
    }
    Ok(mover(
        p,
        Estado::Approved {
            head: Some(head.clone()),
        },
        vec![],
    ))
}

pub(super) fn encolar(p: &Pedido) -> Result<Transicion, Rechazo> {
    Ok(mover(p, Estado::EnColaMerge, vec![]))
}

/// MERGE-REENCOLAR-MISMO-HEAD: vuelta de `Devuelto` a la cola sobre el
/// mismo head. La transición es la misma que `encolar`; el quién y el
/// cuándo (head firmado, entrega verde, origen merge, PM/PO, tope por
/// head) los exige el motor antes de registrar, no la tabla pura.
pub(super) fn reencolar(p: &Pedido) -> Result<Transicion, Rechazo> {
    Ok(mover(p, Estado::EnColaMerge, vec![]))
}

pub(super) fn mergear(p: &Pedido) -> Result<Transicion, Rechazo> {
    // A merged head has nothing left to review (REVISOR-MUERE-CON-PEDIDO).
    Ok(mover(p, Estado::Mergeado, vec![Efecto::StopReviewers]))
}

/// MD-7: the merge verdict is a transition. Green only publishes the
/// commit status; red returns the order (the table adds the notices to
/// `pm` and `tecnica`).
pub(super) fn terminar_gate(p: &Pedido, head: &Sha, verde: bool) -> Result<Transicion, Rechazo> {
    let estado = Efecto::PublicarEstado {
        head: head.clone(),
        verde,
    };
    if verde {
        return Ok(Transicion::nueva(p.clone(), vec![estado]));
    }
    Ok(mover(p, Estado::Devuelto, vec![estado]))
}
