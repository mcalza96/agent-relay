//! Contract table of the order state machine.
//!
//! This module describes the machine; it never moves it. Transitions happen
//! only in `transicion::aplicar` (re-exported here). `is_allowed` is derived
//! from `aplicar`, never a second table: it runs the event against a minimal
//! probe order built in the queried state and reports whether `aplicar`
//! accepts it. A new state or event keeps compiling here by construction;
//! `state_name`/`event_name` stay exhaustive so they still break the build
//! until the new case is covered, the same pattern `transicion.rs` uses.
//!
//! Single writer: `relay-log` is the only crate that opens `eventos.db`
//! read-write (SQLite WAL). The motor writes through it (`registrar`,
//! `proyectar_recibo`); every other crate reads through `consultas` or the
//! projections. The `single_writer` architecture test pins this: any raw
//! read-write open of the event store outside `relay-log` fails the build.

use crate::estado::{Estado, Intento, Pedido};
use crate::evento::Evento;
use crate::ids::{NumeroPr, Sha, Ticket};

pub use crate::transicion::{aplicar, Rechazo, Transicion};

/// The only crate allowed to open the event store read-write.
pub const SINGLE_WRITER_CRATE: &str = "relay-log";

/// File name of the event store under `<inbox>/.relay`.
/// Mirrors `relay-log`'s store name; `relay-core` cannot depend on `relay-log`
/// (that would be a cycle), so the value lives here as contract.
pub const EVENT_STORE_FILE: &str = "eventos.db";

/// Which crate may open `file_name` read-write: the single writer for the
/// event store, nothing for any other file.
#[must_use]
pub fn writer_for(file_name: &str) -> Option<&'static str> {
    if file_name == EVENT_STORE_FILE {
        Some(SINGLE_WRITER_CRATE)
    } else {
        None
    }
}

/// Short stable name of a state. Exhaustive: a new state breaks the build.
#[must_use]
pub fn state_name(state: &Estado) -> &'static str {
    match state {
        Estado::Alta => "Alta",
        Estado::Encolado => "Encolado",
        Estado::Trabajando => "Trabajando",
        Estado::Entregado => "Entregado",
        Estado::EnRevision => "EnRevision",
        Estado::PrAbierta { .. } => "PrAbierta",
        Estado::Firmada { .. } => "Firmada",
        Estado::EnColaMerge => "EnColaMerge",
        Estado::Mergeado => "Mergeado",
        Estado::Cerrado => "Cerrado",
        Estado::Detenido => "Detenido",
        Estado::Caido => "Caido",
        Estado::Devuelto => "Devuelto",
        Estado::Descartado => "Descartado",
    }
}

/// Short stable name of an event. Exhaustive: a new event breaks the build.
#[must_use]
pub fn event_name(event: &Evento) -> &'static str {
    match event {
        Evento::Lanzado { .. } => "Lanzado",
        Evento::Arrancado { .. } => "Arrancado",
        Evento::Entregado { .. } => "Entregado",
        Evento::ARevision { .. } => "ARevision",
        Evento::PrAbierta { .. } => "PrAbierta",
        Evento::Firmada { .. } => "Firmada",
        Evento::EncoladaMerge { .. } => "EncoladaMerge",
        Evento::Mergeada { .. } => "Mergeada",
        Evento::Cerrado { .. } => "Cerrado",
        Evento::Detenido { .. } => "Detenido",
        Evento::Caido { .. } => "Caido",
        Evento::Devuelto { .. } => "Devuelto",
        Evento::Descartado { .. } => "Descartado",
        Evento::Reintentado { .. } => "Reintentado",
        Evento::GateTerminado { .. } => "GateTerminado",
    }
}

/// Whether `(state, event)` may happen, derived from `aplicar`: it holds
/// exactly when `aplicar` accepts the event on a probe order built in
/// `state` (see `probe_for`). Descriptive only: it returns a bool and never
/// builds a `Transicion` for the caller.
#[must_use]
pub fn is_allowed(state: &Estado, event: &Evento) -> bool {
    probe_for(state, event).is_some_and(|probe| aplicar(&probe, event).is_ok())
}

/// Minimal probe order in `state` for the queried event: same order id as
/// the event (anything else fails with `PedidoDistinto` before the table is
/// even consulted), the queried state verbatim, and filler for everything
/// the table does not judge. The filler is permissive on purpose so that
/// state validity decides the outcome:
/// - `rama` comes from a `Lanzado` event, so launching is judged by state;
/// - the state's own PR number is kept when it carries one, a `Firmada`
///   event over a PR-less state gets a stand-in (a signature needs a
///   registered PR), and a `PrAbierta` event over a PR-less probe registers
///   freely;
/// - events that need a known attempt (`Arrancado`, `Entregado`, `Caido`)
///   find it announced without a session; events that need a fresh attempt
///   (`Lanzado`, `Reintentado`) find an empty log.
///
/// Head mismatches still reject: a `Firmada` for another `head` fails on a
/// real order too, so the probe reports it.
fn probe_for(state: &Estado, event: &Evento) -> Option<Pedido> {
    let ticket = Ticket::nuevo("pedido-sonda").ok()?;
    let base = Sha::nuevo("ab12cd34").ok()?;
    let pr_fallback = NumeroPr::nuevo(7).ok()?;
    let rama = match event {
        Evento::Lanzado { rama, .. } => rama.clone(),
        _ => "dev/sonda".to_string(),
    };
    let mut probe = Pedido::nuevo(event.pedido().clone(), ticket, rama);
    let pr = match state {
        Estado::PrAbierta { pr: Some(n), .. } => Some(*n),
        _ => None,
    };
    let pr = match event {
        Evento::Firmada { .. } if pr.is_none() => Some(pr_fallback),
        _ => pr,
    };
    if let Some(n) = pr {
        probe.registrar_pr(n);
    }
    match event {
        Evento::Arrancado { intento, .. }
        | Evento::Entregado { intento, .. }
        | Evento::Caido { intento, .. } => {
            probe.agregar_intento(Intento::nuevo(intento.clone(), base, None));
        }
        _ => {}
    }
    probe.fijar_estado(state.clone());
    Some(probe)
}
