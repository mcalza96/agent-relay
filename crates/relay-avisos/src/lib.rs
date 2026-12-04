//! Routing, authorization and identity as typed capacity (RUST-31).
//!
//! No sender picks a mailbox: it declares a class and [`ruteo`] decides.
//! Authorization receives a [`Capacidad`] and an action and answers
//! [`Permitido`] or [`Denegado`] with a recipe that tells how to fix it.
//! Identity is rebuilt from the session registry in one place
//! ([`identidad::desde_sesion`]), never inherited from the environment.
#![forbid(unsafe_code)]

pub mod autorizacion;
pub mod dueno;
pub mod identidad;
pub mod resuelto;
pub mod ruteo;

pub use autorizacion::{Decision, Denegado, Marca, Tipo};
pub use dueno::{clase_dueno, es_pregunta, etiqueta_dueno};
pub use identidad::{Resolucion, desde_sesion};
pub use resuelto::{Evidencia, referencia_de};
pub use ruteo::{Clase, Modo};

/// Library errors (`anyhow` only lives in `relay-cli`).
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Unknown routing class or authorization type.
    #[error("unknown name: {0}")]
    Desconocido(String),
    /// I/O while reading the session registry.
    #[error("I/O at {path}: {reason}")]
    Io { path: String, reason: String },
    /// A registry file does not parse.
    #[error("bad JSON at {path}: {reason}")]
    Json { path: String, reason: String },
}
