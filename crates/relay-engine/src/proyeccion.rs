//! proyeccion: parte del dominio relay-engine.
//! El motor (relay-engine) se partió por dominio: este módulo
//! declara solo los hijos que viven en este crate.

pub mod armar;
pub mod cupo;
#[cfg(test)]
pub(crate) mod cupo_fixture;
pub mod diffs;
pub mod recibos;
pub mod tickets;

pub use armar::vista;
pub use armar::{
    entregas_abiertas, entregas_abiertas_con, lanzables, lanzables_con, leer, leer_con, rechazados,
    rechazados_con, Dependencias, Entrada, EntregaAbierta, RechazoVisible,
};
pub use diffs::{CacheDiffs, CliDiffs, Diffs, Pasada};
