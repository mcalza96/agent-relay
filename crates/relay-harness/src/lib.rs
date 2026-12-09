//! `Harness` trait and adapters (epic-rust, `MODULOS.md` §2.4).
#![forbid(unsafe_code)]

pub mod ficticio;
pub mod reclamo;
pub mod sesion;
pub mod testkit;
pub mod trait_harness;

pub use trait_harness::Harness;
