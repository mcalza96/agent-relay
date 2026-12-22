//! `Harness` trait and adapters (epic-rust, `MODULOS.md` §2.4).
#![forbid(unsafe_code)]

pub mod arrancar;
pub mod auxiliares;
pub mod cli_harness;
pub mod despertar_grok;
pub mod despertar_opencode;
pub mod detalle;
pub mod fabrica;
pub mod ficticio;
pub mod fuente_tokens;
pub mod harness_opencode;
pub mod lanzar_claude;
pub mod lanzar_opencode;
pub mod reclamo;
pub mod sesion;
pub mod sesiones;
pub mod sesiones_decision;
pub mod superficie;
pub mod testkit;
pub mod tienda;
pub mod trait_harness;

pub use trait_harness::Harness;
