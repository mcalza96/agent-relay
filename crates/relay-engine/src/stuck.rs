//! Stuck transitory receipts: one owner-wide deadline per state.
//
// Every transitory receipt (`encolado`, `lanzado`, `en_gate`) carries an
// owner-wide deadline. Past it without progress the receipt leaves limbo on
// its own (to `descartado` with reason `atascado: <state> <timeout>`) and the
// PM gets one notice naming it. The row keeps deriving from receipts, so
// dependents unblock with no human.
//
// The deadline lives here and nowhere else: a single constant feeds every
// caller through [`timeout_for`]. There are no per-caller lists of tickets
// or states.
#![forbid(unsafe_code)]

use serde_json::Value;

/// Seconds a transitory receipt may sit without progress (6 h).
pub const STUCK_TIMEOUT_S: f64 = 21_600.0;

/// Receipt states that must never persist forever.
pub const TRANSITORY_STATES: &[&str] = &["encolado", "lanzado", "en_gate"];

/// Canonical transitory name for a receipt status, or `None`.
///
/// Legacy spellings map to the same deadline: queue states stay Spanish, and
/// the canonical English catalog (`queued`, `launched`/`launching`, `in_gate`)
/// resolves to the same owner-wide timeout.
#[must_use]
pub fn canonical(state: &str) -> Option<&'static str> {
    match relay_log::consultas::normalizar(state) {
        "encolado" | "queued" => Some("encolado"),
        "lanzado" | "launched" | "launching" => Some("lanzado"),
        "en_gate" | "in_gate" => Some("en_gate"),
        _ => None,
    }
}

/// Whether a receipt status is transitory (needs a deadline to leave limbo).
#[must_use]
pub fn is_transitory(state: &str) -> bool {
    canonical(state).is_some()
}

/// Deadline for a receipt status, or `None` when the state needs none.
///
/// The single home of every per-state deadline: one constant, one function,
/// no per-caller lists.
#[must_use]
pub fn timeout_for(state: &str) -> Option<f64> {
    canonical(state).map(|_| STUCK_TIMEOUT_S)
}

/// Reason written into the discarded receipt: `atascado: <state> <timeout>s`.
#[must_use]
pub fn reason_for(state: &str) -> Option<String> {
    canonical(state).map(|name| format!("atascado: {name} {}s", STUCK_TIMEOUT_S as u64))
}

/// Whether the receipt was already swept: its reason names a stuck discard.
#[must_use]
pub fn already_swept(receipt: &Value) -> bool {
    receipt
        .get("motivo")
        .and_then(Value::as_str)
        .is_some_and(|reason| reason.starts_with("atascado:"))
}

/// Pure input of one stuck decision.
pub struct Input<'a> {
    /// The receipt's raw `status`.
    pub state: &'a str,
    /// Whether the dev session still runs (only gates `lanzado`).
    pub session_alive: bool,
    /// Whether a live `entrega` of the request waits in the gate queue (only
    /// gates `en_gate`: a running gate still owns the verdict).
    pub gate_live: bool,
    /// Start of the stuck clock (launch, delivery or resume mark); `None`
    /// never expires (fail closed).
    pub started: Option<f64>,
    /// Now, in epoch seconds.
    pub now: f64,
}

/// The discard reason, or `None` when the receipt stays.
///
/// A live dev (`lanzado`) or a live gate row (`en_gate`) owns the receipt:
/// only a dead end past the deadline leaves limbo. `encolado` has no owner,
/// so age alone decides.
#[must_use]
pub fn decide(input: &Input, receipt: &Value) -> Option<String> {
    let name = canonical(input.state)?;
    if already_swept(receipt) {
        return None;
    }
    let started = input.started?;
    if input.now <= started {
        return None;
    }
    if input.now - started <= STUCK_TIMEOUT_S {
        return None;
    }
    match name {
        "lanzado" if input.session_alive => None,
        "en_gate" if input.gate_live => None,
        _ => reason_for(name),
    }
}

/// Start of the stuck clock: the resume mark, the launch record, then the
/// receipt stamps (same priority as the stopped-dev clock, so a resumed dev
/// gets the whole window again).
#[must_use]
pub fn started_of(entry: &Value, receipt: &Value) -> Option<f64> {
    crate::reglas::epoch(receipt.get("reanudado_ts"))
        .or_else(|| crate::reglas::epoch(entry.get("ts")))
        .or_else(|| crate::reglas::epoch(receipt.get("created")))
        .or_else(|| crate::reglas::epoch(receipt.get("ts")))
        .or_else(|| crate::reglas::epoch(receipt.get("fecha")))
        .or_else(|| crate::reglas::epoch(entry.get("created")))
}

/// One notice to the PM for a swept receipt: names the receipt, its state and
/// its reason.
#[must_use]
pub fn notice(ticket: &str, id: &str, state: &str, reason: &str) -> String {
    format!(
        "[stuck] {ticket}: {id} stuck in {state} past {}s with no progress; discarded ({reason}). \
         Relaunch with `relay inbox lanzar --ticket {ticket} --retry` if still wanted.",
        STUCK_TIMEOUT_S as u64
    )
}
