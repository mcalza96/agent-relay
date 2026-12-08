//! Typed cohort (EVENTOS-T1): receipts of orders launched with `eventos: true`
//! advance the projection through `relay_core::aplicar`, one real event per
//! step, instead of rebuilding a snapshot. A step the table refuses refuses
//! the whole write. Orders outside the cohort keep the snapshot path.

use relay_core::estado::{Estado, Pedido};
use relay_core::evento::Evento;
use relay_core::ids::{PedidoId, Ticket};
use relay_core::transicion;
use rusqlite::{params, Transaction};
use serde_json::Value;

use crate::importar::{fallo, nuevo, texto_o};
use crate::importar_chain::cadena;
use crate::{proyeccion, registrar, Error};

/// Receipt key that enrols an order in the cohort at launch.
pub const MARCA: &str = "eventos";
/// Prefix of the `origen` (unique per event) this module writes:
/// `cohorte:<order>#<n>`. It also keeps the membership.
pub const ORIGEN: &str = "cohorte";

fn escritos(tx: &Transaction<'_>, id: &PedidoId) -> Result<i64, Error> {
    Ok(tx.query_row(
        "SELECT COUNT(*) FROM eventos WHERE pedido = ?1 AND origen LIKE ?2",
        params![id.as_str(), format!("{ORIGEN}:%")],
        |fila| fila.get(0),
    )?)
}

/// True when the receipt enrols the order or an earlier write already did.
pub fn es_cohorte(tx: &Transaction<'_>, id: &PedidoId, datos: &Value) -> Result<bool, Error> {
    if datos.get(MARCA).and_then(Value::as_bool) == Some(true) {
        return Ok(true);
    }
    Ok(escritos(tx, id)? > 0)
}

/// The events still missing from `vigente` to `destino`: the suffix of the
/// launch-to-destination chain after the point where it reaches `vigente`.
pub fn pasos(
    vigente: Option<&Pedido>,
    id: &PedidoId,
    datos: &Value,
    destino: &Estado,
    origen: &str,
) -> Result<Vec<Evento>, Error> {
    let completa = cadena(id, datos, destino, origen)?;
    let Some(vigente) = vigente else {
        return Ok(completa);
    };
    let ticket = nuevo(origen, texto_o(datos, "ticket", id.as_str()), Ticket::nuevo)?;
    let rama = texto_o(datos, "branch", "importada").to_string();
    let mut simulado = Pedido::nuevo(id.clone(), ticket, rama);
    for (hechos, evento) in completa.iter().enumerate() {
        if simulado.estado() == vigente.estado() {
            return Ok(completa[hechos..].to_vec());
        }
        simulado = transicion::aplicar(&simulado, evento)
            .map_err(|e| fallo(origen, e))?
            .nuevo_pedido()
            .clone();
    }
    if simulado.estado() == vigente.estado() {
        return Ok(vec![]);
    }
    Err(fallo(
        origen,
        format!(
            "the table does not lead from {} to {}",
            vigente.estado().nombre(),
            destino.nombre()
        ),
    ))
}

/// Applies the missing steps to the stored projection inside `tx`.
pub fn avanzar(
    tx: &Transaction<'_>,
    id: &PedidoId,
    datos: &Value,
    destino: &Estado,
    origen: &str,
) -> Result<Vec<Evento>, Error> {
    let mut vigente = proyeccion::leer(tx, id)?;
    let faltan = pasos(vigente.as_ref(), id, datos, destino, origen)?;
    let mut n = escritos(tx, id)?;
    for evento in &faltan {
        n += 1;
        let actual = match vigente.take() {
            Some(p) => p,
            None => {
                let ticket = nuevo(origen, texto_o(datos, "ticket", id.as_str()), Ticket::nuevo)?;
                Pedido::nuevo(
                    id.clone(),
                    ticket,
                    texto_o(datos, "branch", "importada").to_string(),
                )
            }
        };
        let paso = relay_core::aplicar(&actual, evento)?;
        registrar::escribir(tx, evento, &paso, &format!("{ORIGEN}:{id}#{n}"))?;
        vigente = Some(paso.nuevo_pedido().clone());
    }
    Ok(faltan)
}
