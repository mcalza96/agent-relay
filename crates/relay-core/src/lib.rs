//! Tipos del dominio y maquina de estados pura (epic-rust, `MODULOS.md` §2.0).
//! `deny` (not `forbid`): the `windows` and `macos` modules in `proceso.rs`
//! need `unsafe` for raw OS calls, explicitly allowed there; everywhere
//! else any `unsafe` is still a build error.
#![deny(unsafe_code)]

pub mod avisos_tabla;
pub mod carga;
pub mod dev_limits;
pub mod efecto;
pub mod entorno;
pub mod estado;
pub mod evento;
pub mod fs;
pub mod identidad;
pub mod ids;
pub mod inbox;
pub mod json;
pub mod lectura_acotada;
pub mod legacy;
pub mod logs_dev;
pub mod maquina;
pub mod medida;
pub mod merge_decision;
pub mod names;
pub mod proceso;
pub mod raiz;
pub mod reloj;
pub mod resultado_gate;
pub mod rotation;
pub mod status_table;
pub mod texto;
pub mod ticket_id;
pub mod transicion;
pub mod unbounded_scan;
pub mod veredicto;
pub mod wake;

pub use avisos_tabla::{avisos_de, destinatarios, TABLA};
pub use efecto::Efecto;
pub use merge_decision::{
    merge_decision, Approval, Candados, Decision, MergeFacts, Precheck, MISSING_APPROVAL,
};
/// Single common double (`relay-core::testkit`).
pub mod testkit;
pub mod tiempo;
pub use entorno::{
    agent_relay_dir, casa, dias_desde_civil, dias_desde_civil_checked, epoch_now, now_stamp,
    Entorno, GitHub, Reloj, Sistema,
};
pub use estado::{EscalationClass, Estado, Fase, Fin, Intento, Pedido};
pub use evento::{Actor, ApprovalSource, Evento, Instante};
pub use ids::{
    ArbolId, Buzon, ErrorId, IntentoId, NumeroPr, PedidoId, RaizProyecto, SesionId, Sha, Ticket,
};
pub use legacy::Desconocido;
pub use names::{adapter_name_valid, board_state_of, path_safe_name, BOARD_STATES};
pub use reloj::{epoch_of, fmt_cuando};
pub use texto::{citar, es_palabra, es_palabra_ascii, es_palabra_extendida};
pub use transicion::{aplicar, Rechazo, Transicion};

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
    /// Fija `RaizProyecto`.
    pub raiz: RaizProyecto,
}
