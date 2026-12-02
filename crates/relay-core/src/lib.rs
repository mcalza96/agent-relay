//! Tipos del dominio y maquina de estados pura (epic-rust, `MODULOS.md` §2.0).
#![forbid(unsafe_code)]

pub mod capacidad;
pub mod entorno;
pub mod estado;
pub mod evento;
pub mod ids;
pub mod legacy;

pub use capacidad::{Alcance, Capacidad, Rol};
pub use entorno::{Entorno, Reloj, Sistema};
pub use estado::{Estado, Intento, Pedido};
pub use evento::{Actor, Evento, Instante};
pub use ids::{
    ArbolId, Buzon, ErrorId, IntentoId, NumeroPr, PedidoId, RaizProyecto, SesionId,
    Sha, Ticket,
};
pub use legacy::Desconocido;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Raiz del esquema versionado `schemas/relay-core.v1.json`.
///
/// Existe solo para fijar el contrato con lo no-Rust (plugin buzon-relay en
/// TS, guard de opencode): junta los tipos que se leen de disco en un solo
/// documento y el test `esquema` falla si el generado difiere del publicado.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RelayCoreV1 {
    /// Ejemplo de pedido: fija `Pedido` y todo lo que alcanza.
    pub pedido: Pedido,
    /// Ejemplo de hecho: fija `Evento` y todo lo que alcanza.
    pub evento: Evento,
    /// Fija `Estado`, a donde traduce `desde_legacy`.
    pub estado: Estado,
    /// Fija `Capacidad` y su `Alcance`.
    pub capacidad: Capacidad,
    /// Fija `RaizProyecto`.
    pub raiz: RaizProyecto,
}
