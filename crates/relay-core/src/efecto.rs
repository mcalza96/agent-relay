//! Efectos de una transicion: lo que el motor debe hacer fuera del pedido.
//!
//! `aplicar` es pura y solo devuelve estos efectos; ejecutarlos (detener
//! la sesion, retirar el worktree, publicar el estado) es trabajo del motor
//! (RUST-65), nunca de quien pide la transicion.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::estado::EscalationClass;
use crate::ids::{PedidoId, SesionId, Sha};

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
    /// Detiene la sesion que estaba corriendo (RUST-51 la ejecuta).
    Detener { sesion: SesionId },
    /// Retira el worktree, su target y la rama local del pedido terminal, si
    /// el arbol esta limpio y su punta llego a algun remoto; si no, no borra
    /// nada y avisa a su PM con la ruta y los commits (WORKTREE-AL-CERRAR).
    RetirarWorktree { pedido: PedidoId },
    /// Closes the request's open PR on the forge (if it still owns it): a
    /// discard or close never leaves an open PR behind (CAUSAS-Y-DESCARTE).
    CerrarPr,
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
