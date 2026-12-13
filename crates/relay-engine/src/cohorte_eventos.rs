//! Typed command events (CONS-MAQUINA, ex EVENTOS-T1b): `aprobar`,
//! `encolar_merge` and the merge gate record their own step through
//! `relay_log::registrar` for every order of the PR. An order without a
//! stored projection is a legacy order: it is seeded from its receipt
//! through the history importer (`importar_recibo`, the only place the
//! shortest-path derivation with its fill-in values still lives), never
//! through the live one-transition write; a step the table refuses is an
//! error and writes nothing (fail-closed).

use relay_core::evento::{Actor, Evento, Instante};
use relay_core::ids::PedidoId;
use relay_request::recibos;
use std::path::Path;

/// Builds and records one event per order of PR `pr`; a step the table
/// refuses for an order is returned as an error.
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
