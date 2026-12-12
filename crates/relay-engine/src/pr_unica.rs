//! PR-UNICA-POR-CABEZA (port of `open_pr.exigir_unica`), shared by the
//! motor (`motor_real::abrir_o_reusar`) and `registrar-pr` (`registro_pr`).

use crate::avanzar::Falla;
use crate::motor_real::{recibo_lite, tickets_por_id, Objetivo};
use relay_core::json::texto;
use relay_core::GitHub;
use serde_json::Value;
use std::collections::BTreeMap;

/// PR-UNICA-POR-CABEZA (port of `open_pr.exigir_unica`): the other open PRs
/// of the same ticket and head are closed; a failed close stops here.
pub fn exigir_unica_cabeza(
    gh: &mut (impl GitHub + ?Sized),
    o: &Objetivo,
    pulls: &[relay_git::PullResumida],
    recibos: &[(String, Value)],
    entradas: &BTreeMap<String, Value>,
    propia: Option<u64>,
) -> Result<(), Falla> {
    let lite: Vec<_> = recibos.iter().map(|(pid, d)| recibo_lite(pid, d)).collect();
    let lanz: Vec<_> = entradas
        .iter()
        .map(|(id, e)| relay_request::register_pr::Lanzamiento {
            id: id.clone(),
            ticket: texto(e, "ticket")
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            rama: texto(e, "branch")
                .filter(|s| !s.is_empty())
                .map(str::to_string),
        })
        .collect();
    let por_id = tickets_por_id(entradas);
    let ticket = o
        .pedidos
        .first()
        .map_or(o.nombre, |p| p.1.as_str())
        .to_string();
    let lista: Vec<_> = pulls
        .iter()
        .map(|p| relay_request::register_pr::PullLista {
            numero: p.numero,
            rama: p.rama.clone(),
            cabeza: p.head.to_string(),
        })
        .collect();
    let ajenas = relay_request::register_pr::otras_ajenas(
        &lanz,
        &lite,
        &por_id,
        o.nombre,
        &ticket,
        Some(o.rama),
        o.sha,
        &lista,
        &[],
    );
    let cierres = relay_request::register_pr::exigir_unica(&ajenas, &ticket, o.sha, propia)
        .map_err(Falla::Error)?;
    for relay_request::register_pr::DecisionAjenas::Cerrar { pr, pedido } in cierres {
        gh.cerrar_pr(
            o.proyecto,
            pr,
            &format!(
                "reemplazada por el pedido {} (PR-UNICA-POR-CABEZA)",
                o.nombre
            ),
        )
        .map_err(|e| {
            Falla::Error(format!(
                "no se pudo cerrar la PR #{pr} del pedido {pedido}: {e}; no se abre otra PR"
            ))
        })?;
    }
    Ok(())
}
