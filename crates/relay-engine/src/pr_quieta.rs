//! Quiet open PRs: one next step and one owner, from facts.
//
// Every open PR of the app that a request registered waits on exactly one
// of four facts:
//
// - a red gate: the PM owns the rework/relaunch;
// - a requested signature nobody gave: the PO owns the signature;
// - a green gate plus the signature with no merge queued: the PM owns the
//   merge follow-up (`mergear`);
// - an empty diff against main with the receipt already `closed`: nobody
//   owns anything, the motor closes the PR in GitHub itself.
//
// Past [`DEFAULT_QUIET_MIN`] minutes (a `[topes]` key, same clock as every
// other rule) with no new fact, the rule ensures ONE commitment on
// `--objeto pr:<N>` for the owner and merges the step fact into it
// (COMPROMISO C4); the pass pushes the action `siguiente` derives. A new
// fact (head, gate
// row, signature, `--objeto` message) changes the step or the head and the
// rule drops its mark silently: a fact closes it, never a timeout, so the
// same quiet PR never notifies twice for the same step.

#![forbid(unsafe_code)]

use serde_json::{json, Value};

/// Receipt mark of the quiet watch: the step seen, since when, notified or not.
pub const MARCA_QUIETA: &str = "pr_quieta";

/// Quiet minutes before the single notice, when `[topes]` says nothing.
pub const DEFAULT_QUIETA_MIN: f64 = 30.0;

/// Who owns the next step of a quiet PR.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dueno {
    /// The request PM: rework/relaunch on red, merge follow-up when ready.
    Pm,
    /// The PO: the requested signature.
    Po,
    /// Nobody yet: the step is not actionable (the lens round still runs).
    Nadie,
}

/// The next step of a quiet open PR, in priority order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paso {
    /// The head's lens round still runs: the signature step has not started.
    LentesEnCurso,
    /// The gate judged red: rework and relaunch.
    GateRojo,
    /// The signature was requested and nobody signed.
    FirmaPedida,
    /// Green plus signed with no merge queued: merge it.
    ListaParaMerge,
    /// Empty diff against main with the receipt `closed`: close the PR.
    CierreVacio,
}

impl Paso {
    /// Stable key written in the receipt mark.
    #[must_use]
    pub fn clave(self) -> &'static str {
        match self {
            Paso::LentesEnCurso => "lentes-en-curso",
            Paso::GateRojo => "gate-rojo",
            Paso::FirmaPedida => "firma-pedida",
            Paso::ListaParaMerge => "lista-para-merge",
            Paso::CierreVacio => "cierre-vacio",
        }
    }

    /// Owner of the step.
    #[must_use]
    pub fn dueno(self) -> Dueno {
        match self {
            Paso::LentesEnCurso => Dueno::Nadie,
            Paso::GateRojo | Paso::ListaParaMerge | Paso::CierreVacio => Dueno::Pm,
            Paso::FirmaPedida => Dueno::Po,
        }
    }
}

/// Pure inputs of one quiet-PR decision.
pub struct Entrada {
    /// The forge still reports the PR open and unmerged.
    pub pr_abierta: bool,
    /// The gate judged the head red.
    pub gate_rojo: bool,
    /// The gate judged the head green.
    pub gate_verde: bool,
    /// The PR is registered, so the signature step is open.
    pub firma_pedida: bool,
    /// The head's lens round still runs and its wait has not expired: the
    /// signature step has not started (REVISION-ANTES-DE-FIRMA item 7).
    pub ronda_en_curso: bool,
    /// Moment the round closed or expired: the signature step's clock
    /// origin. `None` reads as now (no round to wait for).
    pub ronda_desde: Option<f64>,
    /// A role signature covers the head.
    pub firmada: bool,
    /// The merge is already queued.
    pub merge_encolado: bool,
    /// The gate queue holds a live merge row for this head: the queue owns
    /// the wait, and an older red row of the same head is superseded.
    pub merge_en_cola: bool,
    /// Merging the head into `origin/main` changes nothing.
    pub diff_vacio: bool,
    /// The receipt already reached `closed`.
    pub recibo_cerrado: bool,
}

/// The next step and its owner, or `None` while something else owns the
/// wait (gate running, merge queued, PR already gone).
#[must_use]
pub fn decidir(e: &Entrada) -> Option<(Paso, Dueno)> {
    if !e.pr_abierta || e.merge_en_cola {
        return None;
    }
    if e.diff_vacio && e.recibo_cerrado {
        let paso = Paso::CierreVacio;
        return Some((paso, paso.dueno()));
    }
    if e.gate_rojo {
        let paso = Paso::GateRojo;
        return Some((paso, paso.dueno()));
    }
    if e.firma_pedida && !e.firmada {
        // Item 7: the signature step (and its clock) starts when the lens
        // round closes or its wait expires; before that it is «lentes en
        // curso» and nothing escalates.
        let paso = if e.ronda_en_curso {
            Paso::LentesEnCurso
        } else {
            Paso::FirmaPedida
        };
        return Some((paso, paso.dueno()));
    }
    if e.gate_verde && e.firmada && !e.merge_encolado {
        let paso = Paso::ListaParaMerge;
        return Some((paso, paso.dueno()));
    }
    None
}

/// Quiet seconds from the `[topes]` minutes.
#[must_use]
pub fn tope_s(topes_min: f64) -> f64 {
    if topes_min.is_finite() && topes_min > 0.0 {
        topes_min * 60.0
    } else {
        DEFAULT_QUIETA_MIN * 60.0
    }
}

/// Fresh watch mark for `(pr, head, paso)` since `desde` (the step's clock
/// origin: now, or the round's close for `firma-pedida`).
#[must_use]
pub fn marca_nueva(pr: u64, head: &str, paso: Paso, desde: f64) -> Value {
    json!({"pr": pr, "head": head, "paso": paso.clave(), "desde": desde, "avisado": false})
}

/// Whether `marca` already watches `(pr, head, paso)`.
#[must_use]
pub fn misma_marca(marca: &Value, pr: u64, head: &str, paso: Paso) -> bool {
    marca.get("pr").and_then(Value::as_u64) == Some(pr)
        && marca.get("head").and_then(Value::as_str) == Some(head)
        && marca.get("paso").and_then(Value::as_str) == Some(paso.clave())
}

/// Whether the watch is due: the same head and step past the timeout with
/// no notice yet. A missing or unreadable clock never fires (fail closed).
#[must_use]
pub fn vencida(marca: &Value, ahora: f64, tope: f64) -> bool {
    if marca.get("avisado").and_then(Value::as_bool) == Some(true) {
        return false;
    }
    match marca.get("desde").and_then(Value::as_f64) {
        Some(desde) if ahora > desde => ahora - desde > tope,
        _ => false,
    }
}

// The owner's notice is worded by `relay_avisos::siguiente` (COMPROMISO
// C4): this rule only supplies the quiet-PR fact and ensures the PR
// commitment the pass later pushes.

/// Comment posted when the motor closes an empty-diff PR itself.
#[must_use]
pub fn texto_cierre(pr: u64, sha: &str) -> String {
    let corto = sha.get(..12).unwrap_or(sha);
    format!(
        "PR #{pr} quieta: diff vacío contra main con recibo closed ({corto}); cierre automático."
    )
}
