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
            // `state_store.py::ESTADOS`; la cola nace en `pending`
            // (`launch_queue.py:257`, `reservas.py:76`) y RUST-22 lo proyecta
            // como `encolado` (`proyectar_recibo::destino`). Sin sesión: `vivo` false.
            "pending" | "encolado" => Self::Encolado,
            // `state_store.py::ESTADOS` (`bloqueado`); `launch.py:311-318` (`blocked`).
            "bloqueado" | "blocked" => Self::Detenido,
            // `launch.py:224` (`lanzado`), `launch.py:322` (`launching`),
            // `reservas.py:61` (`uncertain`): los tres retienen cupo y sesión.
            "lanzado" | "launching" | "uncertain" => Self::Trabajando,
            // `state_store.py::ESTADOS` (`en_gate`, `entregado`) y `importar.rs`
            // (`delivered`): terminó el trabajo, espera veredicto.
            "en_gate" | "delivered" | "entregado" => Self::Entregado,
            "verified" => Self::EnRevision,
            "registrado" => Self::PrAbierta {
                pr: None,
                head: None,
            },
            "firmado" => Self::Approved { head: None },
            // `state_store.py:452` lo deriva de `linea_integrada`; `importar.rs:193`
            // fija este mismo destino antes de llamar al traductor común.
            "integrado" | "mergeado" => Self::Mergeado,
            "superseded" => Self::Devuelto,
            // `state_store.py::ESTADOS` (`excepcion`) y `launch.py:610`
            // (`sin_entrega`): el intento murió sin entregar.
            "sin_entrega" | "excepcion" => Self::Caido,
            // `state_store.py:441/470` (`cerrado`) e `importar.rs:161` (`closed`).
            "cerrado" | "closed" => Self::Cerrado,
            // `state_store.py::ESTADOS` (`descartado`), `importar.rs:162`
            // (`dropped`) y `delivery.py::NO_LANZABLE` (`dropped`).
            "descartado" | "discarded" | "dropped" => Self::Descartado,
            // `deferred`/`returned`/`reported` solo son celdas de STATUS
            // (`board/status.py::CONOCIDOS`): nunca `status` de un recibo.
            otro => return Err(Desconocido::Status(otro.to_string())),
        };
        if (sufijo == ".blocked" || sufijo == ".json.blocked") && estado == Self::Encolado {
            return Ok(Self::Detenido);
        }
        Ok(estado)
    }
}
