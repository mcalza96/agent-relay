//! Comandos del pedido como clientes del registro (epic-rust, `MODULOS.md` §2.5).
#![forbid(unsafe_code)]

pub mod alarmas;
pub mod close;
pub mod deploy;
pub mod integrar_reglas;
pub mod lineas;
pub mod lineas_abrir;
pub mod lineas_cierre;
pub mod lineas_descarte;
pub mod lineas_integra;
pub mod lineas_limpia;
pub mod lineas_remotas;
pub mod lineas_retiro;
pub mod lineas_sync;
pub mod recibo_escritor;
pub mod recibos;
pub mod register_pr;
pub mod retiro;
pub mod revisar;
