//! lanzables: parte del dominio relay-engine.
//! El motor (relay-engine) se partió por dominio: este módulo
//! declara solo los hijos que viven en este crate.

pub mod evaluar;
pub use evaluar::{evaluar, evaluar_sin_cupo, Candidato, Cupo, Fila, Proyeccion};
