//! GATE-PASO backstop: every motor pass steps the gate queue of each
//! gestion that holds queued rows.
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

/// Whether the queue holds a row waiting to start.
#[must_use]
pub fn hay_encolado(gestion: &Path) -> bool {
    relay_gate::cola_io::leer(gestion)
        .map(|filas| filas.iter().any(|f| f.estado == "encolado"))
        .unwrap_or(false)
}

/// Wakes the gate drainer of `gestion` when its queue holds queued rows;
/// an empty queue wakes nothing and spawns no process.
pub fn pasar(gestion: &Path, relay: &Path) {
    pasar_con(gestion, &|g| {
        crate::merge_encolar::despertar_drenador(g, relay);
    });
}

/// [`pasar`] with the wake injected, so tests count wakes without spawning.
pub fn pasar_con(gestion: &Path, despertar: &dyn Fn(&Path)) {
    if hay_encolado(gestion) {
        despertar(gestion);
    }
}
