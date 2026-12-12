//! Launch queue (RUST-52): the open-request chokepoint and the machine quota.
//!
//! `pedido_abierto` decides whether a ticket is already queued (one ticket is
//! never enqueued twice). The fair-share quota is `cupo::reparto`, the one
//! rule. Pure over caller-resolved inputs: the
//! motor state of each entry comes from `messaging.store` in Python and from
//! the file-visible subset in the native gather.

#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};

/// Motor states, as `messaging.store.ESTADOS` plus the legacy readers.
pub const ABIERTOS: &[&str] = &["lanzado", "en_gate", "encolado", "blocked"];
/// Receipt states: only open without `--retry`.
pub const CON_RECIBO: &[&str] = &[
    "entregado",
    "integrado",
    "registrado",
    "firmado",
    "mergeado",
    "closed",
    "discarded",
    "superseded",
    "excepcion",
];
/// States with a PR (`messaging.store.CON_PR`): a request without a line
/// stops blocking its ticket once its PR exists (PR-SIN-LINEA-ABIERTA-YA-NO-FRENA).
pub const CON_PR: &[&str] = &["registrado", "firmado", "mergeado"];
/// Terminal motor states.
pub const TERMINALES: &[&str] = &["closed", "sin_entrega", "discarded", "superseded"];
/// Legacy reader states, still open.
pub const LEGADO: &[&str] = &["vivo", "desconocido"];

/// Motor states that keep a request alive for derivation (`records.VIVOS`
/// plus the legacy readers, like `core.records.vivo`).
pub const VIVOS: &[&str] = &["lanzado", "en_gate", "vivo", "desconocido"];
/// One queue entry with its resolved motor state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntradaCola {
    /// Request id.
    pub id: String,
    /// Ticket it was enqueued for, if any.
    pub ticket: Option<String>,
    /// Resolved motor state (`store.estado_recibo` or the file-visible subset).
    pub estado: String,
}

/// Whether a request in `estado` still blocks its ticket (`store.abierto`).
#[must_use]
pub fn abierto(estado: &str, retry: bool) -> bool {
    let estado = relay_log::consultas::normalizar(estado);
    if TERMINALES.contains(&estado) {
        return false;
    }
    ABIERTOS.contains(&estado)
        || LEGADO.contains(&estado)
        || (!retry && CON_RECIBO.contains(&estado))
}

/// Id of the first open request for `ticket`, like `launch_queue.pedido_abierto`.
///
/// Queue files come first (sorted, as the glob), then the launch log; the
/// first open entry wins. Callers pre-filter `.blocked` files when retrying.
#[must_use]
pub fn pedido_abierto(
    cola: &[EntradaCola],
    registros: &[EntradaCola],
    ticket: &str,
    retry: bool,
) -> Option<String> {
    for e in cola.iter().chain(registros.iter()) {
        if e.ticket.as_deref() == Some(ticket) && abierto(&e.estado, retry) {
            return Some(e.id.clone());
        }
    }
    None
}
