//! Buzones con escritor único: outbox idempotente e IDs monótonos (RUST-30).
//!
//! `relay-notify` es el único escritor de `inbox/*.md` desde esta fase. Mantiene
//! el formato que leen los plugins JS y los harness; la diferencia estructural
//! es que el ID `M-NNN` sale del autoincrement de un outbox SQLite y la clave
//! `(pedido, evento, destinatario)` hace idempotente el reenvío.
#![forbid(unsafe_code)]

pub mod buzon;
pub mod formato;
pub mod outbox;

pub use buzon::{buzones, check, numero, Buzon, Envio, RespuestaEnvio};
pub use formato::Mensaje;
pub use outbox::{Clave, Outbox, Reserva};

/// Errores de la biblioteca (`anyhow` solo vive en `relay-cli`).
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// E/S al leer o escribir el buzón.
    #[error("E/S en {ruta}: {motivo}")]
    Io { ruta: String, motivo: String },
    /// SQLite (apertura, reserva del ID).
    #[error("outbox: {0}")]
    Sql(#[from] rusqlite::Error),
    /// No se pudo tomar el candado exclusivo del buzón.
    #[error("candado: {0}")]
    Candado(String),
    /// Nombre de buzón inválido.
    #[error("buzón inválido: {0}")]
    Buzon(String),
    /// Nombre de remitente inválido.
    #[error("remitente inválido: {0}")]
    Remitente(String),
    /// Mensaje vacío.
    #[error("mensaje vacío")]
    Vacio,
    /// Falta la etiqueta inicial permitida.
    #[error("el mensaje debe empezar con una etiqueta permitida")]
    Etiqueta,
    /// Fecha que no sigue `FMT` ni RFC 3339.
    #[error("fecha ilegible: {0}")]
    Fecha(String),
    /// La clave insertada en la tabla no se pudo releer.
    #[error("sin ID para la clave {0}")]
    SinId(String),
}
