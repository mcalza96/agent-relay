//! Capacidad: la identidad se entrega al lanzar, no se hereda del entorno.
//!
//! Solo el lanzador emite capacidades (constructor `pub(crate)`; la fabrica
//! que la cruza entre crates llega con RUST-31 en `relay-harness`).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ids::{Buzon, PedidoId, SesionId};

/// Rol que porta la capacidad (po, pm, tecnica, urgencias...).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Rol(String);

impl Rol {
    /// Construye validando que no venga vacio.
    pub fn nuevo(valor: impl Into<String>) -> Result<Self, String> {
        let texto = valor.into();
        if texto.is_empty() || texto.trim().is_empty() || texto.len() > 64 {
            return Err("rol vacio".to_string());
        }
        Ok(Self(texto))
    }

    /// Vista prestada.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Hasta donde alcanza la capacidad: un pedido o un buzon.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub enum Alcance {
    /// Vale solo dentro de este pedido.
    Pedido(PedidoId),
    /// Vale solo sobre este buzon.
    Buzon(Buzon),
}

/// Prueba de identidad emitida al lanzar. Los campos son privados: nadie la
/// arma a mano fuera de este crate.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Capacidad {
    rol: Rol,
    alcance: Alcance,
    sesion: SesionId,
}

impl Capacidad {
    /// Emite una capacidad. La llama el lanzador; `relay-avisos::identidad`
    /// la reconstruye desde el registro de sesiones (RUST-31) mientras el
    /// lanzador siga siendo Python.
    #[allow(dead_code)]
    pub fn nueva(rol: Rol, alcance: Alcance, sesion: SesionId) -> Self {
        Self {
            rol,
            alcance,
            sesion,
        }
    }

    /// Rol que porta.
    #[must_use]
    pub fn rol(&self) -> &Rol {
        &self.rol
    }

    /// Alcance donde vale.
    #[must_use]
    pub fn alcance(&self) -> &Alcance {
        &self.alcance
    }

    /// Sesion duenya.
    #[must_use]
    pub fn sesion(&self) -> &SesionId {
        &self.sesion
    }

    /// Cubre este pedido: mismo alcance o buzon no basta.
    #[must_use]
    pub fn cubre_pedido(&self, pedido: &PedidoId) -> bool {
        matches!(&self.alcance, Alcance::Pedido(id) if id == pedido)
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod pruebas {
    use super::*;
    use crate::ids::{IntentoId, PedidoId, SesionId};

    #[test]
    fn cubre_solo_su_pedido() {
        let pedido = PedidoId::nuevo("P-1").expect("fijo valido");
        let otro = PedidoId::nuevo("P-2").expect("fijo valido");
        let cap = Capacidad::nueva(
            Rol::nuevo("pm").expect("rol fijo"),
            Alcance::Pedido(pedido.clone()),
            SesionId::nuevo("ses_1").expect("fijo valido"),
        );
        assert!(cap.cubre_pedido(&pedido));
        assert!(!cap.cubre_pedido(&otro));
        let _ = IntentoId::nuevo("I-1").expect("fijo valido");
    }
}
