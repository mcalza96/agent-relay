//! PR-UNICA-POR-CABEZA (port of `open_pr.exigir_unica`), shared by the
//! motor (`motor_real::abrir_o_reusar`) and `registrar-pr` (`registro_pr`).
//!
//! FUENTE-UNICA-S6 (M-4733, option A, record-then-execute): no close lives
//! here. `exigir_unica` only names the superseded attempts; each one's
//! receipt is marked `superseded` by a machine transition (like
//! `encolar::superseder`), and the single closer —
//! `Registrar::cerrar_superseded`, by world transition — closes their PRs
//! later. A close failure lands in `cierre_pr_fallido`; opening never waits
//! on a dead forge because no forge call happens on this path.

use crate::motor_real::{recibo_lite, tickets_por_id, Objetivo};
use relay_core::json::texto_lleno;
use relay_engine::avanzar::Falla;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::Path;

/// Marks the superseded attempt so the single closer finds it
/// (`Registrar::cerrar_superseded` matches `superseded_by`): a machine
/// transition to `superseded` naming the superseding order. An order
/// already terminal under another word cannot move again, so it only
/// gains the pointer (both shapes feed the closer); either way the mark
/// lands and opening never fails because of it.
fn marcar_superado(root: &Path, pedido: &str, nombre: &str) -> Result<(), String> {
    let causa = format!("reemplazado por el pedido {nombre} (PR-UNICA-POR-CABEZA)");
    let pid = relay_core::ids::PedidoId::nuevo(pedido).map_err(|e| e.to_string())?;
    // Terminal by either witness: the stored projection or the receipt
    // status itself (the writer guards on the status word, so a discarded
    // attempt with no projection row yet is still final). A terminal order
    // cannot move again: it only gains the pointer, which is exactly what
    // the single closer matches on.
    let terminal = relay_log::connect_if_present(&relay_log::ruta_db(root))
        .and_then(|base| relay_log::proyeccion::leer(&base, &pid).ok().flatten())
        .is_some_and(|p| {
            matches!(
                p.estado(),
                relay_core::estado::Estado::Descartado
                    | relay_core::estado::Estado::Caido
                    | relay_core::estado::Estado::Detenido
                    | relay_core::estado::Estado::Cerrado
                    | relay_core::estado::Estado::Mergeado
            )
        })
        || relay_log::receipt_at(root, pedido)
            .and_then(|d| d.get("status").and_then(Value::as_str).map(str::to_string))
            .is_some_and(|e| relay_request::recibo_escritor::rechazar(Some(&e), None).is_some());
    let mut datos = Map::new();
    datos.insert("superseded_by".into(), json!(nombre));
    datos.insert("causa".into(), json!(causa));
    let cambio = relay_request::recibo_escritor::Cambio {
        a: (!terminal).then(|| "superseded".to_string()),
        datos,
        ..Default::default()
    };
    relay_request::recibo_escritor::actualizar(root, pedido, &cambio, "pr-unica")?;
    Ok(())
}

/// PR-UNICA-POR-CABEZA (port of `open_pr.exigir_unica`): the other open PRs
/// of the same ticket and head are marked superseded; the single closer
/// executes the close later, so a failed mark or a dead forge never stops
/// the opening here.
pub fn exigir_unica_cabeza(
    root: &Path,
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
            ticket: texto_lleno(e, "ticket").map(str::to_string),
            rama: texto_lleno(e, "branch").map(str::to_string),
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
        .map_err(|r| match r.pr_viva {
            // The refusal lasts only while that PR's order lives: a wait the
            // pass re-checks as soon as no delivered receipt holds it.
            Some(pr) => Falla::Espera {
                tipo: relay_engine::avanzar::ESPERA_PR_AJENA.into(),
                de: serde_json::json!(pr),
                motivo: r.texto,
            },
            None => Falla::Error(r.texto),
        })?;
    for relay_request::register_pr::DecisionAjenas::Supersede { pr: _, pedido } in cierres {
        marcar_superado(root, &pedido, o.nombre).map_err(Falla::Error)?;
    }
    Ok(())
}
