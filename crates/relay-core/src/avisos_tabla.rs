//! Tabla transicion -> destinatarios de aviso, como dato (`MAQUINA-ESTADOS.md` §5).
//!
//! Cada transicion valida produce exactamente los avisos de esta tabla: el
//! generador de propiedades lo comprueba contra `aplicar`, asi que olvidar un
//! aviso en una transicion nueva rompe el test antes que la rama.

use crate::efecto::Efecto;
use crate::estado::Fase;

/// Una fila de la tabla: de esta fase a esta otra se avisa a estos.
pub struct ReglaAviso {
    /// Fase de origen.
    pub desde: Fase,
    /// Fase de destino.
    pub hasta: Fase,
    /// Destinatarios (`pm`, `po`, `pm-urgencias`), sin duplicados.
    pub para: &'static [&'static str],
}

/// La tabla §5 como dato. `-> Devuelto` no aparece: toda llegada a
/// `Devuelto` avisa al PM, y desde la cola de merge también a `tecnica`
/// (`destinatarios` lo cubre como regla universal).
pub static TABLA: &[ReglaAviso] = &[
    ReglaAviso {
        desde: Fase::Entregado,
        hasta: Fase::EnRevision,
        para: &["pm"],
    },
    ReglaAviso {
        desde: Fase::EnRevision,
        hasta: Fase::PrAbierta,
        para: &["po"],
    },
    ReglaAviso {
        desde: Fase::PrAbierta,
        hasta: Fase::PrAbierta,
        para: &["po"],
    },
    ReglaAviso {
        desde: Fase::Approved,
        hasta: Fase::PrAbierta,
        para: &["po"],
    },
    ReglaAviso {
        desde: Fase::EnColaMerge,
        hasta: Fase::EnColaMerge,
        para: &["pm-urgencias"],
    },
];

/// Destinatarios a avisar al pasar de `desde` a `hasta`, segun §5.
#[must_use]
pub fn destinatarios(desde: Fase, hasta: Fase) -> &'static [&'static str] {
    if hasta == Fase::Devuelto {
        // A red merge gate also reaches the technical role (MD-7).
        if desde == Fase::EnColaMerge {
            return &["pm", "tecnica"];
        }
        return &["pm"];
    }
    TABLA
        .iter()
        .find(|fila| fila.desde == desde && fila.hasta == hasta)
        .map_or(&[], |fila| fila.para)
}

/// Clave idempotente del aviso: `(pedido, desde->hasta, destinatario)`.
#[must_use]
pub fn clave_aviso(pedido: &str, desde: Fase, hasta: Fase, destinatario: &str) -> String {
    format!("{pedido}:{desde:?}->{hasta:?}:{destinatario}")
}

/// Efectos `Avisar` de la transicion, uno por destinatario de la tabla.
#[must_use]
pub fn avisos_de(desde: Fase, hasta: Fase, pedido: &str) -> Vec<Efecto> {
    destinatarios(desde, hasta)
        .iter()
        .map(|d| Efecto::avisar(d, clave_aviso(pedido, desde, hasta, d)))
        .collect()
}
