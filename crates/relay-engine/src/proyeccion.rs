//! proyeccion: parte del dominio relay-engine.
//! El motor (relay-engine) se partió por dominio: este módulo
//! declara solo los hijos que viven en este crate.

pub mod armar;
#[cfg(test)]
mod cupo_fixture;
pub mod cupo;
pub mod diffs;
pub mod recibos;
pub mod tickets;
pub use armar::{
    cerrados_oportunidades, entregas_abiertas, lanzables, leer, Dependencias, Entrada,
    EntregaAbierta,
};
pub use diffs::{CacheDiffs, CliDiffs, Diffs, Pasada};
