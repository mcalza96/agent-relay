//! PR stage of the transition table: open, sign, queue, merge and the
//! merge gate's verdict (MD-7). Split from `transicion.rs` by size.

use super::{con_pr, mover, Rechazo, Transicion};
use crate::efecto::Efecto;
use crate::estado::{Estado, Fase, Pedido};
use crate::ids::{NumeroPr, Sha};

pub(super) fn abrir_pr(p: &Pedido, pr: NumeroPr, head: &Sha) -> Result<Transicion, Rechazo> {
    let mut base = p.clone();
    con_pr(&mut base, pr)?;
    let primera = base.estado().fase() == Fase::EnRevision;
    let mut efectos = vec![];
    if primera {
        efectos.push(Efecto::obligacion("po", "firma"));
    }
    Ok(mover(
        &base,
        Estado::PrAbierta {
            pr: Some(pr),
            head: Some(head.clone()),
        },
        efectos,
    ))
}

pub(super) fn firmar(p: &Pedido, head: &Sha) -> Result<Transicion, Rechazo> {
    if p.pr().is_none() {
        return Err(Rechazo::PrSinRegistrar);
    }
    match p.estado() {
        Estado::Firmada { head: Some(h) } if h == head => Ok(mover(
            p,
            Estado::Firmada {
                head: Some(head.clone()),
            },
            vec![],
        )),
        Estado::PrAbierta { head: Some(h), .. } | Estado::Firmada { head: Some(h) }
            if h != head =>
        {
            Err(Rechazo::HeadDistinto)
        }
        Estado::PrAbierta { .. } | Estado::Firmada { .. } => Ok(mover(
            p,
            Estado::Firmada {
                head: Some(head.clone()),
            },
            vec![],
        )),
        _ => Err(Rechazo::HeadDistinto),
    }
}

pub(super) fn encolar(p: &Pedido) -> Result<Transicion, Rechazo> {
    if p.estado().fase() == Fase::EnColaMerge {
        // `Rojo{Base}`: espera a main verde; se avisa al duenyo de main.
        Ok(mover(
            p,
            Estado::EnColaMerge,
            vec![Efecto::obligacion("pm-urgencias", "arreglar_main")],
        ))
    } else {
        Ok(mover(p, Estado::EnColaMerge, vec![]))
    }
}

pub(super) fn mergear(p: &Pedido) -> Result<Transicion, Rechazo> {
    Ok(mover(p, Estado::Mergeado, vec![]))
}

/// MD-7: the merge verdict is a transition. Green only publishes the
/// commit status; red returns the order with the PM's obligation to fix
/// the PR (the table adds the notices to `pm` and `tecnica`).
pub(super) fn terminar_gate(p: &Pedido, head: &Sha, verde: bool) -> Result<Transicion, Rechazo> {
    let estado = Efecto::PublicarEstado {
        head: head.clone(),
        verde,
    };
    if verde {
        return Ok(Transicion::nueva(p.clone(), vec![estado]));
    }
    Ok(mover(
        p,
        Estado::Devuelto,
        vec![Efecto::obligacion("pm", "arreglar_pr"), estado],
    ))
}
