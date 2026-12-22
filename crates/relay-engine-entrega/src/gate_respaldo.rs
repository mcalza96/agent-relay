//! GATE-PASO backstop: every motor pass steps the gate queue of each
//! gestion that holds a queued row, a running one whose owner is dead, or
//! an approval the enqueue sweep has not read.
//!
//! Enqueue and finish wake the drainer directly, but a dead, hung or slow
//! `gate_cola ejecutar` child leaves the queue stalled with no bound: the
//! backstop below runs on each motor pass and wakes the drainer again, so
//! the next pass restarts what the lost wakeup never started. An empty
//! queue wakes nothing and spawns no process. The wake never blocks the
//! tick: [`crate::merge_encolar::despertar_drenador`] spawns `relay
//! gate_cola paso <gestion>` through [`relay_core::proceso::soltar`],
//! which hands the wait to a reaper thread.
#![forbid(unsafe_code)]

use std::path::Path;

use relay_core::proceso::{duenos, Duenos};
use serde_json::Value;

/// Whether the queue holds a row the next step would move: one waiting to
/// start, or a running one with no live owner, which only the step rescues.
fn hay_trabajo(gestion: &Path) -> bool {
    relay_gate::cola_io::leer(gestion)
        .map(|filas| {
            filas.iter().any(|f| {
                f.estado == "encolado"
                    || (f.estado == "corriendo"
                        && duenos(&Value::Object(f.resto.clone())) != Duenos::Vivo)
            })
        })
        .unwrap_or(false)
}

/// Wakes the gate drainer of `gestion` when its queue has work to move or
/// an approval waits to be queued; otherwise spawns no process.
pub fn pasar(gestion: &Path, relay: &Path) {
    pasar_con(gestion, &|g| {
        crate::merge_encolar::despertar_drenador(g, relay);
    });
}

/// [`pasar`] with the wake injected, so tests count wakes without spawning.
pub fn pasar_con(gestion: &Path, despertar: &dyn Fn(&Path)) {
    if hay_trabajo(gestion) || crate::merge_auto::approval_waits(&gestion.join("inbox")) {
        despertar(gestion);
    }
}
