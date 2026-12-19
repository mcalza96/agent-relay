//! Submódulos de `observar`: formato compartido y muestreo de tokens.
//!
//! El muestreo vive en [`tokens`]: una pasada por sesión del registro,
//! totales por el puerto del harness y relevo sobre el tope por el mismo
//! puerto. El formato compartido (números y sellos) vive en [`formato`].

pub(crate) mod formato;
pub mod tokens;
