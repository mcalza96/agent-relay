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
// other rule) with no new fact, the rule opens ONE `[encargo]` with
// `--objeto pr:<N>` to the owner naming the step. A new fact (head, gate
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
}

/// The next step of a quiet open PR, in priority order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paso {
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
            Paso::GateRojo | Paso::ListaParaMerge | Paso::CierreVacio => Dueno::Pm,
            Paso::FirmaPedida => Dueno::Po,
        }
    }

    /// The step named the way the PM/PO reads it.
    #[must_use]
    pub fn texto(self) -> &'static str {
        match self {
            Paso::GateRojo => "gate en rojo: rework/relanzar",
            Paso::FirmaPedida => "firma pedida sin firmar",
            Paso::ListaParaMerge => "verde + firmada sin encolar: mergear",
            Paso::CierreVacio => "diff vacío contra main con recibo closed: cerrar la PR en GitHub",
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
    /// A role signature covers the head.
    pub firmada: bool,
    /// The merge is already queued.
    pub merge_encolado: bool,
    /// Merging the head into `origin/main` changes nothing.
    pub diff_vacio: bool,
    /// The receipt already reached `closed`.
    pub recibo_cerrado: bool,
}

/// The next step and its owner, or `None` while something else owns the
/// wait (gate running, merge queued, PR already gone).
#[must_use]
pub fn decidir(e: &Entrada) -> Option<(Paso, Dueno)> {
    if !e.pr_abierta {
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
        let paso = Paso::FirmaPedida;
        return Some((paso, paso.dueno()));
    }
    if e.gate_verde && e.firmada && !e.merge_encolado {
        let paso = Paso::ListaParaMerge;
        return Some((paso, paso.dueno()));
    }
    None
}

/// Whether a `closed` receipt with a still-open PR must be retired on the
/// forge: only a proven empty diff closes it (fail closed).
#[must_use]
pub fn debe_cerrar_vacia(recibo_cerrado: bool, pr_abierta: bool, diff_vacio: Option<bool>) -> bool {
    recibo_cerrado && pr_abierta && diff_vacio == Some(true)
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

/// Fresh watch mark for `(pr, head, paso)` at `ahora`.
#[must_use]
pub fn marca_nueva(pr: u64, head: &str, paso: Paso, ahora: f64) -> Value {
    json!({"pr": pr, "head": head, "paso": paso.clave(), "desde": ahora, "avisado": false})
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

/// The single `[encargo]` to the owner: names the ticket, the step, the
/// configured quiet window in minutes and the PR object the facts close.
#[must_use]
pub fn texto_obligacion(
    ticket: &str,
    id: &str,
    pr: u64,
    head: &str,
    paso: Paso,
    tope_min: f64,
) -> String {
    let corto = head.get(..12).unwrap_or(head);
    format!(
        "[encargo] {ticket}: PR #{pr} quieta sin hecho nuevo en {tope_min:.0} min \
         ({id} sobre {corto}); próximo paso: {}. (--objeto pr:{pr})",
        paso.texto()
    )
}

/// Comment posted when the motor closes an empty-diff PR itself.
#[must_use]
pub fn texto_cierre(pr: u64, sha: &str) -> String {
    let corto = sha.get(..12).unwrap_or(sha);
    format!(
        "PR #{pr} quieta: diff vacío contra main con recibo closed ({corto}); cierre automático."
    )
}
