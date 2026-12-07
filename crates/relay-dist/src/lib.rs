//! Distribución del binario y la skill (epic-rust, `MODULOS.md` §2.7).
#![forbid(unsafe_code)]

/// Installed entries stay canonical (RUST-56).
pub mod entradas;
/// Freshness of the installed skill (RUST-56).
pub mod skill;
/// Atomic install and shared snapshots (RUST-56).
pub mod snapshot;
