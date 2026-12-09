//! Routing, authorization and identity as typed capacity (RUST-31).
//!
//! No sender picks a mailbox: it declares a class and [`ruteo`] decides.
//! Authorization receives a [`Capacidad`] and an action and answers
//! [`Permitido`] or [`Denegado`] with a recipe that tells how to fix it.
//! Identity is rebuilt from the session registry in one place
//! ([`identidad::desde_sesion`]), never inherited from the environment.
#![forbid(unsafe_code)]

pub mod autorizacion;
pub mod disco;
pub mod drenar;
pub mod dueno;
pub mod encargos;
pub mod envio;
pub mod evidencia;
pub mod identidad;
pub mod limpieza;
pub mod messaging;
pub mod obligaciones;
pub mod resuelto;
pub mod ruteo;
pub mod terminados;
pub mod trabados;

pub use autorizacion::{Decision, Denegado, Marca, Tipo};
pub use drenar::Reporte;
pub use dueno::{es_pregunta, etiqueta_dueno};
pub use identidad::{desde_sesion, Resolucion};
pub use obligaciones::{buzon_para, epoch_of, fmt_cuando, plazo_secs, vigente, Obligacion};
pub use resuelto::{referencia_de, Evidencia};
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
    /// SQLite or mailbox failure while draining notices.
    #[error("drain: {0}")]
    Drenaje(String),
}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Self::Drenaje(e.to_string())
    }
}

impl From<relay_log::Error> for Error {
    fn from(e: relay_log::Error) -> Self {
        Self::Drenaje(e.to_string())
    }
}

impl From<relay_notify::Error> for Error {
    fn from(e: relay_notify::Error) -> Self {
        Self::Drenaje(e.to_string())
    }
}
