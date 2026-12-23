//! Opencode wake transport: hands an already-decided notice to a session.
//!
//! The engine decides when and who; this module only answers whether the
//! notice went out. No own queue, no leadership, no timers of its own.
//!
//! - Unknown, archived or busy session (`time_busy` over `time_idle`): unsent,
//!   without touching the service.
//! - Service or quota error: unsent, so the round retries.
//! - Any other free session goes out through `session.prompt` with
//!   `delivery: queue`.
//!
//! Out of scope on purpose: session resolution, registration and the sweep
//! policy stay with the engine; the transport takes the session id directly.

#![forbid(unsafe_code)]

use crate::harness_opencode::ApiOpencode;
use crate::sesion::{Estado, ObservarSesion, Opencode};

/// Hand `aviso` to the free session `sesion` (`session.prompt`, queued).
///
/// `true` means the service took the notice. A session the store does not
/// see as free, or a service that refuses the call, reads as unsent
/// (`false`): the round ends at once and the next one retries.
pub fn entregar<A: ApiOpencode>(tienda: &Opencode, api: &mut A, sesion: &str, aviso: &str) -> bool {
    if !libre(tienda, sesion) {
        return false;
    }
    let datos = serde_json::json!({"text": aviso, "delivery": "queue"}).to_string();
    api.api("session.prompt", Some(sesion), Some(&datos), &[])
        .is_ok()
}

/// Resume `sesion` with `aviso` even while it is busy
/// (DEV-NO-CIERRA-ESPERANDO): a dev whose turn ended with its own background
/// command still running gets one prompt queued into the same session, so the
/// command's result reaches it when it ends and the dev can deliver. Unlike
/// [`entregar`], busy does not refuse (the prompt queues behind the running
/// turn); a session the store does not keep (missing, archived) is refused.
pub fn reanudar<A: ApiOpencode>(tienda: &Opencode, api: &mut A, sesion: &str, aviso: &str) -> bool {
    if matches!(tienda.estado(sesion), Ok(Estado::Muerta) | Err(_)) {
        return false;
    }
    let datos = serde_json::json!({"text": aviso, "delivery": "queue"}).to_string();
    api.api("session.prompt", Some(sesion), Some(&datos), &[])
        .is_ok()
}

/// Put `sesion` on `modelo` (`<provider>/<id>`, the role's model in
/// `proyecto.toml`) before a notice: `Ok(true)` when it switched, `Ok(false)`
/// when it already ran on it.
///
/// # Errors
/// A model without a provider, or the service refusing `session.switchModel`.
pub fn fijar_modelo<A: ApiOpencode>(
    tienda: &Opencode,
    api: &mut A,
    sesion: &str,
    modelo: &str,
) -> Result<bool, String> {
    let Some((proveedor, id)) = modelo.split_once('/') else {
        return Err(format!("modelo sin proveedor: {modelo}"));
    };
    if tienda.modelo(sesion).as_deref() == Some(modelo) {
        return Ok(false);
    }
    let datos = serde_json::json!({"model": {"id": id, "providerID": proveedor}}).to_string();
    api.api("session.switchModel", Some(sesion), Some(&datos), &[])?;
    Ok(true)
}

/// A session takes a notice only while the store sees it free and idle.
fn libre(tienda: &Opencode, sesion: &str) -> bool {
    matches!(tienda.estado(sesion), Ok(Estado::Inactiva))
}
