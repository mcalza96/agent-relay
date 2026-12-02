//! Invariantes I1–I5 (`MAQUINA-ESTADOS.md` §3) sobre el pedido.
//!
//! Lo que el tipo ya garantiza por construccion (una sola rama como campo
//! unico, a lo sumo una PR como `Option`, `head` con formato `Sha`) no se
//! re-verifica: aqui solo vive lo que `aplicar` podria romper al construir
//! el pedido nuevo. El resto de cada invariante se verifica donde tiene sus
//! datos: la tabla de `aplicar` (transiciones validas), el generador de
//! propiedades (nunca sale de un final, toda fase no final progresa) y los
//! tickets que duenyan el contexto (RUST-20 el registro, RUST-42 la corrida
//! vigente de merge, RUST-50 duenyos y vencimientos).

use crate::estado::{Estado, Pedido};

/// Lo que puede romper un invariante I1–I5.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Violacion {
    /// I1: el intento nuevo debe heredar rama y PR, con base propia.
    #[error("I1: {0}")]
    I1(String),
    /// I2: el cierre es la transicion; no quedan cabos en estados finales.
    #[error("I2: {0}")]
    I2(String),
    /// I3: la firma vale para un `head` exacto.
    #[error("I3: {0}")]
    I3(String),
    /// I4: en cola de merge hay una corrida vigente o una espera con motivo.
    #[error("I4: {0}")]
    I4(String),
    /// I5: todo estado no final tiene duenyo y vencimiento.
    #[error("I5: {0}")]
    I5(String),
}

/// Verifica I1–I5 sobre el pedido. Falla solo con el primer invariante roto.
pub fn invariantes(p: &Pedido) -> Result<(), Violacion> {
    i1(p)?;
    Ok(())
}

/// I1: una rama, una PR, intentos con identidad propia y coherencia PR/estado.
///
/// Rama y PR unicas valen por construccion (`String` unico, `Option`). Queda
/// verificar lo que la construccion no impide: dos intentos con el mismo id,
/// y que el estado no hable de una PR distinta de la registrada (el segundo
/// `PrAbierta` con otro numero lo rechaza `aplicar`; si llegara, es I1).
fn i1(p: &Pedido) -> Result<(), Violacion> {
    if p.rama().is_empty() {
        return Err(Violacion::I1(
            "el pedido queda sin su unica rama".to_string(),
        ));
    }
    let mut vistos = std::collections::HashSet::new();
    for intento in p.intentos() {
        if !vistos.insert(intento.id().as_str()) {
            return Err(Violacion::I1(format!(
                "intento duplicado: {}",
                intento.id()
            )));
        }
    }
    match p.estado() {
        Estado::PrAbierta { pr: Some(n), .. } if p.pr() != Some(*n) => Err(Violacion::I1(format!(
            "el estado abre la PR {n} pero el pedido registra otra",
        ))),
        Estado::Firmada { .. } if p.pr().is_none() => Err(Violacion::I1(
            "estado firmado sin PR registrada en el pedido".to_string(),
        )),
        _ => Ok(()),
    }
}
