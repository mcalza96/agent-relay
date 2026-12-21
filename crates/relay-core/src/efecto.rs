//! Efectos de una transicion: lo que el motor debe hacer fuera del pedido.
//!
//! `aplicar` es pura y solo devuelve estos efectos; ejecutarlos (enviar el
//! aviso, pedir el gate, lanzar o detener la sesion) es trabajo del motor
//! (RUST-65), nunca de quien pide la transicion.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::estado::EscalationClass;
use crate::ids::{ArbolId, IntentoId, PedidoId, SesionId, Sha};

/// Outbox recipient of [`Efecto::PublicarEstado`]: the engine, not a mailbox.
pub const DESTINO_GITHUB: &str = "github";

/// Outbox recipient of [`Efecto::Detener`]: the engine stops the session.
pub const DESTINO_DETENER: &str = "detener";

/// Outbox recipient of [`Efecto::RetirarWorktree`]: the engine retires it.
pub const DESTINO_RETIRAR: &str = "retirar-worktree";

/// Outbox recipient of [`Efecto::LaunchReviewers`]: the engine enqueues the
/// reviewer round.
pub const DESTINO_REVISORES: &str = "revisores";

/// Outbox recipient of [`Efecto::StopReviewers`]: the engine stops the
/// request's live reviewers.
pub const DESTINO_DETENER_REVISORES: &str = "detener-revisores";

/// Outbox recipient of [`Efecto::CerrarPr`]: the engine closes the request's
/// open PR on the forge.
pub const DESTINO_CERRAR_PR: &str = "cerrar-pr";

/// Lo que una transicion le pide al motor, fuera del pedido.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub enum Efecto {
    /// Avisa una vez, con clave `(pedido, transicion, destinatario)`.
    Avisar {
        /// Who receives it: a role of the table (`avisos_tabla`).
        destinatario: String,
        /// Clave idempotente del aviso, derivada del evento.
        clave: String,
    },
    /// Pide una corrida del gate sobre este arbol (RUST-40/41 la ejecutan).
    PedirGate { arbol: ArbolId },
    /// Lanza la sesion del intento nuevo (RUST-51 la ejecuta).
    Lanzar { intento: IntentoId },
    /// Detiene la sesion que estaba corriendo (RUST-51 la ejecuta).
    Detener { sesion: SesionId },
    /// Retira el worktree, su target y la rama local del pedido terminal, si
    /// el arbol esta limpio y su punta llego a algun remoto; si no, no borra
    /// nada y avisa a su PM con la ruta y los commits (WORKTREE-AL-CERRAR).
    RetirarWorktree { pedido: PedidoId },
    /// Closes the request's open PR on the forge (if it still owns it): a
    /// discard or close never leaves an open PR behind (CAUSAS-Y-DESCARTE).
    CerrarPr,
    /// Despierta la sesion dormida de un buzon con su aviso (RUST-54 la ejecuta
    /// via `Harness::despertar`; el ancla de foco la aporta el nucleo, no el adapter).
    Despertar { buzon: String, sesion: String },
    /// Publishes the `agent-relay/gate` commit status for `head` on GitHub.
    PublicarEstado { head: Sha, verde: bool },
    /// Enqueues the reviewer round for the PR's new `head` (RONDA-POR-HEAD):
    /// only a head that differs from the one the order already stood on.
    LaunchReviewers { head: Sha },
    /// Stops the live reviewers of a merged, closed or discarded request
    /// and retires their pending rounds (REVISOR-MUERE-CON-PEDIDO): a
    /// reviewer never outlives the request it reviews.
    StopReviewers,
    /// Opens the single commitment that owes this order's judgment to the
    /// `po` mailbox (ESTADO-ESCALADO). The engine resolves the role; the
    /// effect carries no mailbox literal.
    Escalar { class: EscalationClass },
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

    /// Wake-up for a sleeping mailbox session, run by the engine.
    #[must_use]
    pub fn despertar(buzon: &str, sesion: &str) -> Self {
        Self::Despertar {
            buzon: buzon.to_string(),
            sesion: sesion.to_string(),
        }
    }
}
