//! Efectos de una transicion: lo que el motor debe hacer fuera del pedido.
//!
//! `aplicar` es pura y solo devuelve estos efectos; ejecutarlos (enviar el
//! aviso, abrir la obligacion, pedir el gate, lanzar o detener la sesion) es
//! trabajo del motor (RUST-65), nunca de quien pide la transicion.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ids::{ArbolId, IntentoId, SesionId, Sha};

/// Outbox recipient of [`Efecto::PublicarEstado`]: the engine, not a mailbox.
pub const DESTINO_GITHUB: &str = "github";

/// Lo que una transicion le pide al motor, fuera del pedido.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub enum Efecto {
    /// Avisa una vez, con clave `(pedido, transicion, destinatario)`.
    Avisar {
        /// Quien recibe: `pm`, `po` o `pm-urgencias` (duenyo de main).
        destinatario: String,
        /// Clave idempotente del aviso, derivada del evento.
        clave: String,
    },
    /// Abre una obligacion con vencimiento para el duenyo del estado.
    Obligacion {
        /// Quien debe cumplirla (`pm`, `po`, `pm-urgencias`).
        dueno: String,
        /// Plazo nominal (`revision_min`, `firma`, `arreglar_main`): el motor
        /// lo convierte a instante con el `Reloj` inyectado (RUST-50).
        vence: String,
    },
    /// Pide una corrida del gate sobre este arbol (RUST-40/41 la ejecutan).
    PedirGate { arbol: ArbolId },
    /// Lanza la sesion del intento nuevo (RUST-51 la ejecuta).
    Lanzar { intento: IntentoId },
    /// Detiene la sesion que estaba corriendo (RUST-51 la ejecuta).
    Detener { sesion: SesionId },
    /// Despierta la sesion dormida de un buzon con su aviso (RUST-54 la ejecuta
    /// via `Harness::despertar`; el ancla de foco la aporta el nucleo, no el adapter).
    Despertar { buzon: String, sesion: String },
    /// Publishes the `agent-relay/gate` commit status for `head` on GitHub.
    PublicarEstado { head: Sha, verde: bool },
}

impl Efecto {
    /// Aviso con su clave idempotente ya armada.
    #[must_use]
    pub fn avisar(destinatario: &str, clave: String) -> Self {
        Self::Avisar {
            destinatario: destinatario.to_string(),
            clave,
        }
    }

    /// Obligacion con plazo nominal; el motor la fecha con su reloj.
    #[must_use]
    pub fn obligacion(dueno: &str, vence: &str) -> Self {
        Self::Obligacion {
            dueno: dueno.to_string(),
            vence: vence.to_string(),
        }
    }

    /// Es un aviso a este destinatario.
    #[must_use]
    pub fn avisa_a(&self, destinatario: &str) -> bool {
        matches!(
            self,
            Self::Avisar { destinatario: d, .. } if d == destinatario
        )
    }

    /// Wake-up for a sleeping mailbox session, run by the engine.
    #[must_use]
    pub fn despertar(buzon: &str, sesion: &str) -> Self {
        Self::Despertar {
            buzon: buzon.to_string(),
            sesion: sesion.to_string(),
        }
    }
}
