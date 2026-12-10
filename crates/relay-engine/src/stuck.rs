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
//
// Age is only the minimum threshold. Past it, the sweep needs a fact without
// an owner: `encolado` with no queue file sustaining it, `lanzado` with no
// live dev, `en_gate` with no live row and no green verdict (a dead gate
// without a verdict, or a red one with no new row). Legitimate waits — quota,
// dependencies, a green gate awaiting register/signature — keep their
// receipt however old.
#![forbid(unsafe_code)]

use std::path::Path;

use serde_json::Value;

use crate::lanzador::tick::qdir;

/// Seconds a transitory receipt may sit without progress (6 h).
pub const STUCK_TIMEOUT_S: f64 = 21_600.0;

/// Terminal status every discard path writes in the same step.
///
/// The old spelling (`descartado`); readers normalize it to `discarded`
/// through `relay_log::consultas::normalizar`, so both spellings count as
/// terminal everywhere.
pub const DISCARDED_STATUS: &str = "descartado";

/// The terminal receipt every discard path writes in the same step.
///
/// One shared function for `descartar`, `Stuck` and the one-shot migration:
/// the receipt status plus its motive. Each path adds its own clock stamp
/// on top (`fecha` in the CLI, `avisado_ts` in the motor).
#[must_use]
pub fn discard_fields(reason: &str) -> serde_json::Map<String, serde_json::Value> {
    serde_json::Map::from_iter([
        (
            "status".to_string(),
            serde_json::Value::String(DISCARDED_STATUS.to_string()),
        ),
        (
            "motivo".to_string(),
            serde_json::Value::String(reason.to_string()),
        ),
    ])
}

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

/// What the gate already judged for one pedido.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateVerdict {
    /// The gate passed: the receipt waits for register/signature, not for
    /// the gate. A green gate leaves the receipt `en_gate` until it is
    /// signed, with no live row behind it.
    Green,
    /// The gate failed it (`rojo`, `error`): a dead end with no new row.
    Red,
}

/// Pure input of one stuck decision.
pub struct Input<'a> {
    /// The receipt's raw `status`.
    pub state: &'a str,
    /// Whether the dev session still runs (only gates `lanzado`).
    pub session_alive: bool,
    /// Whether a queue file still sustains the pedido (only gates
    /// `encolado`): `.json`, `.json.claim` or `.json.blocked`. Waiting for
    /// quota or a dependency is legitimate, however old.
    pub queue_held: bool,
    /// Whether a live `entrega` of the request waits in the gate queue (only
    /// gates `en_gate`: a running gate still owns the verdict).
    pub gate_live: bool,
    /// The gate's latest verdict for the pedido (only gates `en_gate` with
    /// no live row): a green verdict still owns the receipt, a red one or
    /// no verdict at all (the gate died mid-run, case 72913) lets it go.
    pub gate_verdict: Option<GateVerdict>,
    /// Start of the stuck clock (launch, delivery or resume mark); `None`
    /// never expires (fail closed).
    pub started: Option<f64>,
    /// Now, in epoch seconds.
    pub now: f64,
}

/// The discard reason, or `None` when the receipt stays.
///
/// Age is only the minimum threshold: past it, only a fact without an owner
/// leaves limbo. A live dev (`lanzado`), a queue file (`encolado`), a live
/// gate row or a green verdict (`en_gate`) owns the receipt; a dead end past
/// the deadline does not.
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
        "encolado" if input.queue_held => None,
        "lanzado" if input.session_alive => None,
        "en_gate" if input.gate_live || input.gate_verdict == Some(GateVerdict::Green) => None,
        _ => reason_for(name),
    }
}

/// Whether a queue file still sustains `id` in the launch queue of `inbox`:
/// `.json`, `.json.claim` or `.json.blocked`. A discarded file sustains
/// nothing. Existence (not parseability) decides: an unreadable file still
/// names a wait the sweeper must not invent away.
#[must_use]
pub fn queue_held(inbox: &Path, id: &str) -> bool {
    [".json", ".json.claim", ".json.blocked"]
        .iter()
        .any(|suffix| qdir(inbox).join(format!("{id}{suffix}")).exists())
}

/// The gate's latest verdict for `id` over `entrega` rows (the queue
/// projection): the row's own record wins over the row state, and the newest
/// row (highest `seq`) wins over older ones. `ok` maps to green,
/// `rojo`/`error` to red; `interrumpido` without a record (the gate died
/// without judging, case 72913), `espera`, `reemplazado` rows, merges and
/// unknown strings map to no verdict. Live rows carry no verdict: the caller
/// keeps those through `gate_live`.
#[must_use]
pub fn gate_verdict(rows: &[relay_gate::cola::Entrada], id: &str) -> Option<GateVerdict> {
    let mut latest: Option<&relay_gate::cola::Entrada> = None;
    for row in rows.iter().filter(|row| {
        row.tipo == "entrega"
            && row.estado != relay_gate::cola::REEMPLAZADO
            && (row.resto.get("request_id").and_then(Value::as_str) == Some(id)
                || row
                    .resto
                    .get("origen")
                    .and_then(|origen| origen.get("request_id"))
                    .and_then(Value::as_str)
                    == Some(id))
    }) {
        if latest.is_none_or(|best: &relay_gate::cola::Entrada| row.seq >= best.seq) {
            latest = Some(row);
        }
    }
    let row = latest?;
    for estado in row
        .veredicto
        .as_ref()
        .map(|record| record.estado.as_str())
        .into_iter()
        .chain(std::iter::once(row.estado.as_str()))
    {
        match estado {
            "ok" => return Some(GateVerdict::Green),
            "rojo" | "error" => return Some(GateVerdict::Red),
            _ => {}
        }
    }
    None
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
