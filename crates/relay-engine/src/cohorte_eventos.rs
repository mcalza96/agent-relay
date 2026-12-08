//! EVENTOS-T1b: `aprobar` and `encolar_merge` record their own step as a
//! typed event for the orders of the PR that belong to the typed cohort.
//! Orders outside the cohort are untouched (legacy path).

use relay_core::evento::{Actor, Evento, Instante};
use relay_core::ids::PedidoId;
use relay_request::recibos;
use std::path::Path;

/// Builds and records one event per order of PR `pr`; a step the table
/// refuses for a cohort order is returned as an error.
pub fn registrar(
    root: &Path,
    pr: u64,
    actor: &str,
    en: &str,
    hecho: impl Fn(PedidoId, Actor, Instante) -> Evento,
) -> Result<usize, String> {
    let pedidos = recibos::pedidos_de_pr(root, pr);
    let ruta = relay_log::ruta_db(root);
    if pedidos.is_empty() || !ruta.is_file() {
        return Ok(0);
    }
    let mut registrados = 0;
    let mut base = relay_log::conectar(&ruta).map_err(|e| e.to_string())?;
    for id in pedidos {
        let evento = hecho(
            PedidoId::nuevo(id.as_str()).map_err(|e| e.to_string())?,
            Actor::nuevo(actor)?,
            Instante::nuevo(en)?,
        );
        let hecho = relay_log::cohorte::registrar_si_cohorte(&mut base, &evento)
            .map_err(|e| format!("{id}: {e}"))?;
        registrados += usize::from(hecho.is_some());
    }
    Ok(registrados)
}
