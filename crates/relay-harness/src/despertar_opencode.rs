//! Opencode wake transport: an already-decided notice, with expiry.
//!
//! Ports the delivery half of the opencode adapter (`Opencode.enviar` and
//! the round `dispatch`) under the 2026-12-08 re-spec:
//! the engine decides when and who; this module only hands the notice to
//! the opencode session and answers whether it went out. No own queue, no
//! leadership, no timers of its own.
//!
//! Contract (parity P1–P7, D1–D4 in the R1 report):
//!
//! - Expired (`reloj` at or past `expira_en`) reads as unsent without
//!   touching the service; a fresh notice may still go out right after,
//!   so the round never stays blocked.
//! - Unknown or archived session reads as unsent (Python raised
//!   `SesionMuerta`; the transport answers instead, fail-closed).
//! - Busy session (`time_busy` over `time_idle`) reads as unsent without
//!   touching the service (Python raised `SesionOcupada`; `dispatch`
//!   answered `False`).
//! - Service or quota error reads as unsent (quota matches Python; a hard
//!   service error answers `false` here while Python raised — the 91A
//!   `entregar` already reads every service error as unsent so the round
//!   retries).
//! - Any other free session goes out through `session.prompt` with
//!   `delivery: queue`, like `sessions.api`, and answers `true`.
//!
//! Out of scope on purpose: session resolution (`_find_session`, registry
//! first and then the bounded scan), `_reap`, `_activos`, `--pm`
//! registration and the sweep policy all stay with the engine nucleus and
//! later tickets (RUST-55 owns the wake rounds, RUST-93B3 the registry
//! writes); the transport takes the session id directly. The store opens
//! read-only with the same 60 s bound Python enforced.

#![forbid(unsafe_code)]

use relay_core::entorno::Reloj;
use relay_core::evento::Instante;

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

/// Hand an already-decided notice to `sesion` before its deadline.
///
/// An expired notice never reaches the service and answers `false`; a
/// fresh one follows the [`entregar`] contract. The clock arrives injected
/// ([`Reloj`]): the transport owns no clock and no timers.
pub fn despertar<A: ApiOpencode, R: Reloj>(
    tienda: &Opencode,
    api: &mut A,
    reloj: &R,
    sesion: &str,
    aviso: &str,
    expira_en: &Instante,
) -> bool {
    if reloj.ahora().as_str() >= expira_en.as_str() {
        return false;
    }
    entregar(tienda, api, sesion, aviso)
}

/// A session takes a notice only while the store sees it free and idle.
fn libre(tienda: &Opencode, sesion: &str) -> bool {
    matches!(tienda.estado(sesion), Ok(Estado::Inactiva))
}
