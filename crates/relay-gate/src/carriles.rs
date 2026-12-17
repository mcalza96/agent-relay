//! Extra delivery lane: the pure quota rule of the gate drainer.
//!
//! Merges take `concurrencia` and never wait behind deliveries; deliveries
//! share `concurrencia + carril` slots (GATE-CARRIL-ENTREGA), so with no
//! merge running two deliveries use both. The port of
//! `scripts/gate/lanes.py` opened the lane only while a merge ran, which
//! left a slot idle behind a single delivery (criterion 3). The caller
//! applies its priority key and passes the explicit order; this module
//! only picks the first eligible one.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// One queued order, as the bridge sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pedido {
    pub id: String,
    pub estado: String,
    #[serde(rename = "tipo")]
    pub clase: String,
    #[serde(default)]
    pub seq: u64,
}

/// Top of the lane: 0 turns it off; invalid clamps fail-closed.
#[must_use]
pub fn cupo(valor: Option<i64>, defecto: i64) -> i64 {
    valor.unwrap_or(defecto).max(0)
}

/// The queued order that may claim a slot, or none. Never mutates.
#[must_use]
pub fn reclamable(
    pedidos: &[Pedido],
    concurrencia: usize,
    carril: usize,
    orden: &[String],
) -> Option<String> {
    let corriendo: Vec<&Pedido> = pedidos.iter().filter(|p| p.estado == "corriendo").collect();
    let merges = corriendo.iter().filter(|p| p.clase == "merge").count();
    let tope = concurrencia + carril;
    let lugar: BTreeMap<&str, usize> = orden
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i))
        .collect();
    let mut encolados: Vec<&Pedido> = pedidos.iter().filter(|p| p.estado == "encolado").collect();
    encolados.sort_by_key(|p| {
        (
            lugar.get(p.id.as_str()).copied().unwrap_or(usize::MAX),
            p.seq,
        )
    });
    for pedido in encolados {
        let cabe = if pedido.clase == "merge" {
            merges < concurrencia
        } else {
            corriendo.len() < tope
        };
        if cabe {
            return Some(pedido.id.clone());
        }
    }
    None
}
