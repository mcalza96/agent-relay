//! Row-level STATUS.md view (RUST-70): single-row edits and derived states.
//!
//! Pure half of `scripts/board/status.py`. The Python bridge gathers files,
//! receipts, git facts and launch records (the seams the tests double stay
//! there); every decision and every cell rewrite lives here, over caller
//! provided text, so the rest of a file stays byte-identical.
#![forbid(unsafe_code)]

mod cita;
mod derivar;
mod escribe;
mod fila;
mod freno;
mod manual;

pub use cita::{citas, texto_auto};
pub use derivar::{
    deriva_returned, derivar, fecha_iso, marca_returned_fecha, pedido_posterior, siguiente_parte,
    Derivado, Entrega, Hechos, Lanzamiento,
};
pub use escribe::{escribir_celda, escribir_celdas, escribir_columna};
pub use fila::{celdas, es_ticket, estado_de};
pub use freno::{nota_revision, veredicto, FalloLado};
pub use manual::{
    candidatas, decidir, deps_de_argumento, es_dependencia, es_pm, fila_alta, revisar,
    validar_marcar, validar_pm, Candidata, Decision,
};

use thiserror::Error;

/// States derived from receipts and `origin/main`; never written by hand.
pub const DERIVADOS: &[&str] = &["pending", "in progress", "reported", "closed"];
/// States a human writes; the derived ones are recomputed, never stored.
pub const MANUALES: &[&str] = &["deferred", "dropped", "returned"];
/// Every known state, longest first (the match order of `estado_de`).
pub const CONOCIDOS: &[&str] = &[
    "in progress",
    "reported",
    "deferred",
    "returned",
    "pending",
    "dropped",
    "closed",
];

/// Reason template per derived state (`MOTIVOS`).
#[must_use]
pub fn motivo_base(derivado: &str) -> Option<&'static str> {
    match derivado {
        "closed" => Some("entrega en origin/main"),
        "reported" => Some("PR registrada abierta en el recibo"),
        "returned" => Some("revisión devuelta del recibo vigente"),
        "in progress" => Some("pedido vivo o entrega sin integrar"),
        "pending" => Some("sin pedido vivo ni entrega en main"),
        _ => None,
    }
}

/// Longest a state cell may grow (`MAX_CELDA`).
pub const MAX_CELDA: usize = 200;
/// Verdict line prefix of the record brake (`PREFIJO`).
pub const PREFIJO: &str = "ESTADO-SIN-RETROCESO";
/// Infrastructure-error prefix (`PREFIJO_ERROR`).
pub const PREFIJO_ERROR: &str = "ESTADO-SIN-RETROCESO-ERROR (infraestructura)";
/// The queue's no-verdict marker, kept as a literal tie (`SIN_VEREDICTO`).
pub const SIN_VEREDICTO: &str = "sin veredicto";

/// What went wrong while deciding or rewriting a row.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum Error {
    /// Business rejection: the exact Spanish recipe the bridge raises.
    #[error("{0}")]
    Rechazo(String),
    /// The file moved under the lock, a row is missing or duplicated.
    #[error("cambio")]
    Cambio,
}

fn rechazo(texto: impl Into<String>) -> Error {
    Error::Rechazo(texto.into())
}

/// Build a rejection from another board module (`archivo`, `reunir`).
pub(crate) fn reject(texto: impl Into<String>) -> Error {
    rechazo(texto)
}
