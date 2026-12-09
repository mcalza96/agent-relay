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

use crate::importar::{fallo, nuevo, pr_de, sha_de, texto_o};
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

/// The state a cohort receipt stands for: its legacy status, refined by the
/// PR fields `registrar-pr` adds without changing `status` (T1b).
pub fn destino(datos: &Value, legado: Estado) -> Estado {
    match (legado, pr_de(datos)) {
        (Estado::Entregado | Estado::EnRevision, Some(pr)) => Estado::PrAbierta {
            pr: Some(pr),
            head: sha_de(datos, &["pr_head", "commit"]),
        },
        (legado, _) => legado,
    }
}

/// A receipt cannot say «signed» or «queued»: those come as their own events.
/// Rewriting the same PR head keeps them; a new head reopens the PR (the
/// signature falls), which the table allows from `PrAbierta` and `Firmada`.
fn misma_pr(vigente: &Estado, destino: &Estado, completa: &[Evento]) -> Option<Vec<Evento>> {
    let Estado::PrAbierta { head, .. } = destino else {
        return None;
    };
    match vigente {
        Estado::EnColaMerge => Some(vec![]),
        Estado::Firmada { head: firmado } if firmado == head => Some(vec![]),
        Estado::PrAbierta { .. } | Estado::Firmada { .. } => {
            Some(completa.last().cloned().into_iter().collect())
        }
        _ => None,
    }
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
    if vigente.estado() == destino {
        return Ok(vec![]);
    }
    if let Some(faltan) = misma_pr(vigente.estado(), destino, &completa) {
        return Ok(faltan);
    }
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
    let destino = &self::destino(datos, destino.clone());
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

/// Records a command's own event (`Firmada`, `EncoladaMerge`) for a cohort
/// order; orders outside the cohort are left to the legacy path (`None`).
pub fn registrar_si_cohorte(
    base: &mut rusqlite::Connection,
    evento: &Evento,
) -> Result<Option<relay_core::transicion::Transicion>, Error> {
    let tx = base.transaction()?;
    let n = escritos(&tx, evento.pedido())?;
    drop(tx);
    if n == 0 {
        return Ok(None);
    }
    let origen = format!("{ORIGEN}:{}#{}", evento.pedido(), n + 1);
    registrar::registrar(base, evento, &origen, None).map(Some)
}
