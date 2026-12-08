//! Gate by tree: typed verdict, event book and language-agnostic runner.
//!
//! `MODULOS.md` §2.3: the gate takes an `ArbolId` and returns a
//! [`verdict::Verdict`]. It knows no orders. The outcome is a type,
//! not text (MAQUINA-ESTADOS §2.5, family C).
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
pub mod drenar;
pub mod evidencia;
pub mod heredado;
pub mod junit;
mod nulo;
pub mod red;
pub mod resumen;
pub mod runner;
pub mod tipos_test;
pub mod tree;
pub mod verdict;

pub use book::{Book, GateFinished};
pub use verdict::{Attribution, Context, Origin, TestId, Verdict};

/// What can fail in this library (`thiserror`, no `anyhow`).
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// One of the 13 known values is missing from the total mapping.
    #[error("unmapped result: {0}")]
    UnknownResult(String),
    /// A `Red` without attribution is never guessed.
    #[error("red without attribution: {0}")]
    RedWithoutAttribution(String),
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
}
