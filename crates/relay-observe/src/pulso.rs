//! Pulse derivation over drained inputs (RUST-81).
//!
//! Gathering (mailboxes, receipts, gate queue, ports, git) stays in the
//! caller; every decision over the drained inputs lives here. The single
//! entry point is [`foto::foto`], which takes one JSON payload with explicit
//! epochs and thresholds, so this module never reads the clock or the
//! environment.
#![forbid(unsafe_code)]

pub mod carga;
pub mod foto;
pub mod roles;
pub mod sellos;

use serde_json::Value;

pub(crate) fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

pub(crate) fn redondea1(x: f64) -> f64 {
    (x * 10.0).round_ties_even() / 10.0
}

/// Whether a drained model name stays in the model count: everything but
/// the `<synthetic>` sampler mark, whose messages never happened.
pub fn countable_model(modelo: Option<&str>) -> bool {
    modelo != Some("<synthetic>")
}
