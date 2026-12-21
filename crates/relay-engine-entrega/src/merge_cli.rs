//! `relay dev_worktree mergear <root> (--pedido ID | --pr N)` native (was
//! `approvals._mergear_encolado`/`_encolar_cli`): resolves the request or
//! the line of the PR and queues the merge over the registered head. The
//! queue worker completes it with its turn; the precheck's refusal is an
//! error here.

use crate::merge_auto::{merge_si_cumple_con, Auto, Resultado, Veredicto};
use relay_core::GitHub;
use relay_git::arbol::Git;
use relay_request::recibos;
use serde_json::{json, Value};
use std::path::Path;

pub const MSJ_SIN_ROJO_CON_PEDIDO: &str =
    "--sin-rojo solo vale en el retoque del PO (mergear --pr \
     sin pedido registrado); en el camino registrado el gate ya corrió en registrar-pr";

pub struct Mergear<'a> {
    pub root: &'a Path,
    pub pedido: Option<&'a str>,
    pub pr: Option<u64>,
    pub candados_ok: Option<&'a str>,
    pub sin_rojo: Option<&'a str>,
    pub head: Option<&'a str>,
    pub git: &'a dyn Git,
    pub forja: &'a dyn GitHub,
    pub relay: &'a Path,
}

/// The request to merge: an explicit request, or the PR's single request.
fn resolver(m: &Mergear) -> Result<String, String> {
    if let Some(id) = m.pedido {
        return Ok(id.to_string());
    }
    let pr = m.pr.ok_or("indica --pedido o --pr")?;
    let hallados = recibos::pedidos_de_pr(m.root, pr);
    if hallados.is_empty() {
        return Err(format!(
            "PR #{pr} sin pedido: no hay retoque propio; crea el pedido con un PM"
        ));
    }
    match hallados.as_slice() {
        [uno] => Ok(uno.clone()),
        _ => Err(format!(
            "PR #{pr}: {} entregas pendientes lo registran; usa --pedido",
            hallados.len()
        )),
    }
}

pub fn mergear(m: &Mergear) -> Result<Value, String> {
    let id = resolver(m)?;
    if m.sin_rojo.is_some_and(|s| !s.trim().is_empty()) {
        return Err(MSJ_SIN_ROJO_CON_PEDIDO.to_string());
    }
    let pr = match m.pr {
        Some(pr) => pr,
        None => relay_engine_base::receipt_base::show(m.root, &id)
            .and_then(|d| d.get("pr").cloned())
            .and_then(|v| v.as_u64())
            .ok_or_else(|| format!("{id}: sin PR registrada; corre registrar-pr"))?,
    };
    // The same decision point as the drainer: same precheck, same preview
    // rule, same pending/rejected outcome.
    let auto = Auto {
        root: m.root,
        pr,
        git: m.git,
        forja: m.forja,
        relay: m.relay,
    };
    match merge_si_cumple_con(&auto, m.head, m.candados_ok, Some(id.as_str()))? {
        Veredicto::Procede(Resultado::Encolado(g)) => {
            Ok(json!({"estado": "merge-encolado", "gate_pedido": g}))
        }
        Veredicto::Procede(Resultado::Rechazado(motivo))
        | Veredicto::Procede(Resultado::Pendiente(motivo)) => Err(motivo),
        Veredicto::NoProcede(motivo) => Err(motivo.motivo()),
    }
}
