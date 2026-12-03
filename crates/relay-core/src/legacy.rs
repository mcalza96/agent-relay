//! Lectura del vocabulario legado: `status` del recibo mas sufijo del archivo.
//!
//! Cubre todos los valores que hoy aparecen en `inbox/.lanzar/`; lo demas es
//! error, nunca un default silencioso.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::estado::Estado;

/// Lo que falla al traducir un recibo legado a [`Estado`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub enum Desconocido {
    /// `status` fuera de los valores que hoy aparecen.
    #[error("status legado desconocido: {0}")]
    Status(String),
    /// Sufijo de archivo fuera de los que hoy aparecen.
    #[error("sufijo legado desconocido: {0}")]
    Sufijo(String),
}

impl Estado {
    /// Traduce `(status, sufijo)` legado a `Estado`.
    ///
    /// El sufijo de descarte manda sobre el `status` interno: un
    /// `.json.discarded` ya salio del flujo aunque el texto diga otra cosa.
    /// Un `.json.blocked` sobre un pedido en cola lo deja detenido.
    /// `registrado` y `firmado` llegan sin PR ni `head` en estos dos datos:
    /// quedan en `None` y RUST-21 los enriquece desde el recibo.
    pub fn desde_legacy(status: &str, sufijo: &str) -> Result<Self, Desconocido> {
        const SUFIJOS: [&str; 9] = [
            "",
            ".json",
            ".claim",
            ".delivery",
            ".blocked",
            ".discarded",
            ".json.claim",
            ".json.blocked",
            ".json.discarded",
        ];
        if !SUFIJOS.contains(&sufijo) {
            return Err(Desconocido::Sufijo(sufijo.to_string()));
        }
        if sufijo == ".discarded" || sufijo == ".json.discarded" {
            return Ok(Self::Descartado);
        }
        let estado = match status {
            "encolado" => Self::Encolado,
            "bloqueado" | "blocked" => Self::Detenido,
            "lanzado" | "launching" | "uncertain" => Self::Trabajando,
            "en_gate" | "delivered" | "entregado" => Self::Entregado,
            "verified" => Self::EnRevision,
            "registrado" => Self::PrAbierta {
                pr: None,
                head: None,
            },
            "firmado" => Self::Firmada { head: None },
            "mergeado" => Self::Mergeado,
            "superseded" => Self::Devuelto,
            "sin_entrega" | "excepcion" => Self::Caido,
            "closed" => Self::Cerrado,
            "descartado" | "discarded" | "dropped" => Self::Descartado,
            otro => return Err(Desconocido::Status(otro.to_string())),
        };
        if (sufijo == ".blocked" || sufijo == ".json.blocked") && estado == Self::Encolado {
            return Ok(Self::Detenido);
        }
        Ok(estado)
    }
}
