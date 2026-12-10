//! Contract table of the order state machine.
//!
//! This module describes the machine; it never moves it. Transitions happen
//! only in `transicion::aplicar` (re-exported here); the table below mirrors
//! which `(state, event)` pairs are legal so readers share one source. Every
//! match over `Estado` or `Evento` is exhaustive on purpose: adding a state
//! or an event fails to compile here until the new case is covered, the same
//! pattern `transicion.rs` uses.
//!
//! Single writer: `relay-log` is the only crate that opens `eventos.db`
//! read-write (SQLite WAL). The motor writes through it (`registrar`,
//! `proyectar_recibo`); every other crate reads through `consultas` or the
//! projections. The `single_writer` architecture test pins this: any raw
//! read-write open of the event store outside `relay-log` fails the build.

use crate::estado::Estado;
use crate::evento::Evento;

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

/// Whether `(state, event)` may happen, mirroring `aplicar`'s valid arms.
/// Descriptive only: it returns a bool and never builds a `Transicion`.
/// Exhaustive on both axes: a new state or event breaks the build here too.
#[must_use]
pub fn is_allowed(state: &Estado, event: &Evento) -> bool {
    match event {
        Evento::Lanzado { .. } => match state {
            Estado::Alta => true,
            Estado::Encolado | Estado::Trabajando | Estado::Entregado => false,
            Estado::EnRevision | Estado::PrAbierta { .. } => false,
            Estado::Firmada { .. } | Estado::EnColaMerge | Estado::Mergeado => false,
            Estado::Cerrado | Estado::Detenido | Estado::Caido => false,
            Estado::Devuelto | Estado::Descartado => false,
        },
        Evento::Arrancado { .. } => match state {
            Estado::Encolado => true,
            Estado::Alta | Estado::Trabajando | Estado::Entregado => false,
            Estado::EnRevision | Estado::PrAbierta { .. } => false,
            Estado::Firmada { .. } | Estado::EnColaMerge | Estado::Mergeado => false,
            Estado::Cerrado | Estado::Detenido | Estado::Caido => false,
            Estado::Devuelto | Estado::Descartado => false,
        },
        Evento::Entregado { .. } => match state {
            Estado::Trabajando | Estado::Entregado => true,
            Estado::Alta | Estado::Encolado | Estado::EnRevision => false,
            Estado::PrAbierta { .. } | Estado::Firmada { .. } => false,
            Estado::EnColaMerge | Estado::Mergeado | Estado::Cerrado => false,
            Estado::Detenido | Estado::Caido | Estado::Devuelto => false,
            Estado::Descartado => false,
        },
        Evento::ARevision { .. } => match state {
            Estado::Entregado => true,
            Estado::Alta | Estado::Encolado | Estado::Trabajando => false,
            Estado::EnRevision | Estado::PrAbierta { .. } => false,
            Estado::Firmada { .. } | Estado::EnColaMerge | Estado::Mergeado => false,
            Estado::Cerrado | Estado::Detenido | Estado::Caido => false,
            Estado::Devuelto | Estado::Descartado => false,
        },
        Evento::PrAbierta { .. } => match state {
            Estado::EnRevision | Estado::PrAbierta { .. } => true,
            Estado::Firmada { .. } => true,
            Estado::Alta | Estado::Encolado | Estado::Trabajando => false,
            Estado::Entregado | Estado::EnColaMerge | Estado::Mergeado => false,
            Estado::Cerrado | Estado::Detenido | Estado::Caido => false,
            Estado::Devuelto | Estado::Descartado => false,
        },
        Evento::Firmada { .. } => match state {
            Estado::PrAbierta { .. } | Estado::Firmada { .. } => true,
            Estado::Alta | Estado::Encolado | Estado::Trabajando => false,
            Estado::Entregado | Estado::EnRevision => false,
            Estado::EnColaMerge | Estado::Mergeado | Estado::Cerrado => false,
            Estado::Detenido | Estado::Caido | Estado::Devuelto => false,
            Estado::Descartado => false,
        },
        Evento::EncoladaMerge { .. } => match state {
            Estado::Firmada { .. } | Estado::EnColaMerge => true,
            Estado::Alta | Estado::Encolado | Estado::Trabajando => false,
            Estado::Entregado | Estado::EnRevision => false,
            Estado::PrAbierta { .. } | Estado::Mergeado | Estado::Cerrado => false,
            Estado::Detenido | Estado::Caido | Estado::Devuelto => false,
            Estado::Descartado => false,
        },
        Evento::Mergeada { .. } => match state {
            Estado::EnColaMerge | Estado::Mergeado => true,
            Estado::Alta | Estado::Encolado | Estado::Trabajando => false,
            Estado::Entregado | Estado::EnRevision => false,
            Estado::PrAbierta { .. } | Estado::Firmada { .. } => false,
            Estado::Cerrado | Estado::Detenido | Estado::Caido => false,
            Estado::Devuelto | Estado::Descartado => false,
        },
        Evento::Cerrado { .. } => match state {
            Estado::Mergeado | Estado::Cerrado => true,
            Estado::Alta | Estado::Encolado | Estado::Trabajando => false,
            Estado::Entregado | Estado::EnRevision => false,
            Estado::PrAbierta { .. } | Estado::Firmada { .. } => false,
            Estado::EnColaMerge | Estado::Detenido | Estado::Caido => false,
            Estado::Devuelto | Estado::Descartado => false,
        },
        Evento::Detenido { .. } => match state {
            Estado::Encolado | Estado::Trabajando => true,
            Estado::Entregado | Estado::EnRevision => true,
            Estado::Alta | Estado::PrAbierta { .. } => false,
            Estado::Firmada { .. } | Estado::EnColaMerge | Estado::Mergeado => false,
            Estado::Cerrado | Estado::Detenido | Estado::Caido => false,
            Estado::Devuelto | Estado::Descartado => false,
        },
        Evento::Caido { .. } => match state {
            Estado::Encolado | Estado::Trabajando => true,
            Estado::Entregado => true,
            Estado::Alta | Estado::EnRevision => false,
            Estado::PrAbierta { .. } | Estado::Firmada { .. } => false,
            Estado::EnColaMerge | Estado::Mergeado | Estado::Cerrado => false,
            Estado::Detenido | Estado::Caido | Estado::Devuelto => false,
            Estado::Descartado => false,
        },
        Evento::Devuelto { .. } => match state {
            Estado::Entregado | Estado::EnRevision => true,
            Estado::PrAbierta { .. } | Estado::Firmada { .. } => true,
            Estado::EnColaMerge => true,
            Estado::Alta | Estado::Encolado | Estado::Trabajando => false,
            Estado::Mergeado | Estado::Cerrado | Estado::Detenido => false,
            Estado::Caido | Estado::Devuelto | Estado::Descartado => false,
        },
        Evento::Descartado { .. } => match state {
            Estado::Cerrado | Estado::Descartado => false,
            Estado::Alta | Estado::Encolado | Estado::Trabajando => true,
            Estado::Entregado | Estado::EnRevision => true,
            Estado::PrAbierta { .. } | Estado::Firmada { .. } => true,
            Estado::EnColaMerge | Estado::Mergeado => true,
            Estado::Detenido | Estado::Caido | Estado::Devuelto => true,
        },
        Evento::Reintentado { .. } => match state {
            Estado::Detenido | Estado::Caido => true,
            Estado::Devuelto => true,
            Estado::Alta | Estado::Encolado | Estado::Trabajando => false,
            Estado::Entregado | Estado::EnRevision => false,
            Estado::PrAbierta { .. } | Estado::Firmada { .. } => false,
            Estado::EnColaMerge | Estado::Mergeado | Estado::Cerrado => false,
            Estado::Descartado => false,
        },
        Evento::GateTerminado { verde, .. } => match state {
            Estado::EnColaMerge => true,
            Estado::Mergeado => *verde,
            Estado::Alta | Estado::Encolado | Estado::Trabajando => false,
            Estado::Entregado | Estado::EnRevision => false,
            Estado::PrAbierta { .. } | Estado::Firmada { .. } => false,
            Estado::Cerrado | Estado::Detenido | Estado::Caido => false,
            Estado::Devuelto | Estado::Descartado => false,
        },
    }
}
