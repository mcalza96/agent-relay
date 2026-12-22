//! lanzables: parte del dominio relay-engine.
//! El motor (relay-engine) se partió por dominio: este módulo
//! declara solo los hijos que viven en este crate.

pub mod evaluar;
pub use evaluar::{evaluar, Candidato, Cupo, Fila, Proyeccion};
