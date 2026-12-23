//! Gate by tree: verdict helpers, event book and language-agnostic runner.
//!
//! `MODULOS.md` §2.3: the gate takes an `ArbolId` and runs its phases.
//! It knows no orders.
#![forbid(unsafe_code)]

pub mod arbol_config;
pub mod arbol_fuente;
pub mod arbol_generado;
pub mod arbol_limpieza;
pub mod atribucion;
pub mod book;
pub mod borrados;
pub mod candados;
pub mod carriles;
pub mod cola;
pub mod cola_estado;
pub mod cola_io;
pub mod cola_linea;
pub mod cola_reintento;
pub mod delivery;
pub mod evidencia;
pub mod heredado;
pub mod junit;
mod nulo;
pub mod paso;
pub mod ranuras;
pub mod ratchet;
pub mod reencolable;
pub mod resumen;
pub mod runner;
pub mod seleccion;
pub mod tipos_test;
pub mod tree;
pub mod verdict;

/// What can fail in this library (`thiserror`, no `anyhow`).
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Invalid id (newtypes from `relay-core`).
    #[error("id: {0}")]
    Id(#[from] relay_core::ids::ErrorId),
    /// Serialization of the book or the projection.
    #[error("JSON: {reason}")]
    Json { reason: String },
    /// I/O of the book or the gate fixtures.
    #[error("I/O at {path}: {reason}")]
    Io { path: String, reason: String },
    /// A bridge payload value has an unexpected type.
    #[error("payload: {0}")]
    Payload(String),
    /// The judged tree itself is refused before any test runs (its config, or
    /// a gate key changed without the seal): the same tree is refused again.
    #[error("{0}")]
    Refused(String),
    /// Low free disk on the volume where the gate compiles
    /// (GATE-DISCO-SE-REINTENTA): a condition of the machine, never a
    /// verdict on the tree. Typed so the queue can tell it from any other
    /// failure without reading the message, and carry the numbers with it.
    #[error("disco bajo en {donde}: {libre_gb:.1} GB libres < {min_gb:.0} GB, el gate no compila sin espacio (compila en TMPDIR o en CARGO_TARGET_DIR: apúntalos a un volumen con espacio)")]
    DiscoBajo {
        donde: String,
        libre_gb: f64,
        min_gb: f64,
    },
}
