//! lanzador: parte del dominio relay-engine-entrega.
//! El motor (relay-engine) se partió por dominio: este módulo
//! declara solo los hijos que viven en este crate.

pub mod auto;
pub mod reap;
pub mod reintento;
