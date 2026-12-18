//! Submódulos de `observar`: formato compartido, indicadores y muestreo de
//! tokens.
//!
//! El muestreo vive en [`tokens`]: una pasada por sesión del registro,
//! totales por el puerto del harness y relevo sobre el tope por el mismo
//! puerto.

pub(crate) mod formato;
pub mod indicadores;
pub mod tokens;
