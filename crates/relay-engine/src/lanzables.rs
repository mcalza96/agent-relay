//! Launch planner (RUST-52): launchables as a query over the projection.
//!
//! The motor launches only tickets without a [`Motivo`]. The evaluation is
//! pure over [`Proyeccion`]: whoever feeds the projection (the native CLI or
//! the Python bridge) resolves files, sessions and the clock first. Every
//! user-facing string matches `board/launchable.py` exactly.

#![forbid(unsafe_code)]

pub mod deps;
pub mod espera;
pub mod evaluar;
pub mod motivo;

pub use deps::{deps_crudos, deps_fila, pm_de_lane, sin_campos, sin_lanzar};
pub use espera::{Espera, EstadoEspera, espera, glob_match, minutos_de_instante, resolver_espera};
pub use evaluar::{Candidato, Cupo, Fila, Proyeccion, evaluar, evaluar_sin_cupo};
pub use motivo::Motivo;
