//! RUST-65: engine reactions as pure decisions over one receipt.
//!
//! Each reaction reads the receipt (`datos`), the open dependencies the
//! caller resolved and the evidence the bridge gathered (live session,
//! launch epoch, now, threshold), and returns the effect to apply. The
//! effects themselves (projecting the receipt, the notice) stay in the
//! Python rule, which only executes what this module decides.
#![forbid(unsafe_code)]

use serde_json::{json, Value};

/// Name of the rule, also the `regla` of the wait it writes.
pub const RESUME: &str = "resume";

/// What `resume` asks the engine to do with a receipt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resume {
    /// The awaited dependency closed: one notice, and the wait is removed.
    Retomar { de: String },
    /// Stopped without commit: write the wait (`ticket` with a dependency,
    /// `sin-causa` without one; only the latter notifies the PM).
    Esperar { de: Option<String> },
}

/// Evidence for one `resume` decision.
pub struct Entrada<'a> {
    pub datos: &'a Value,
    pub de: &'a Value,
    pub vivo: bool,
    pub inicio: Option<f64>,
    pub ahora: f64,
    pub tope_s: f64,
}

/// Open dependencies as the engine passes them: one string or a list.
pub fn dependencias(valor: &Value) -> Vec<String> {
    match valor {
        Value::String(s) if !s.is_empty() => vec![s.clone()],
        Value::Array(lista) => {
            let mut deps: Vec<String> = lista
                .iter()
                .filter_map(Value::as_str)
                .filter(|d| !d.is_empty())
                .map(String::from)
                .collect();
            deps.sort();
            deps
        }
        _ => Vec::new(),
    }
}

fn verdadero(valor: Option<&Value>) -> bool {
    match valor {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

/// Launched, without commit, without a live dev and past the threshold.
fn detenido(e: &Entrada) -> bool {
    if e.datos.get("status").and_then(Value::as_str) != Some("lanzado")
        || verdadero(e.datos.get("commit"))
        || verdadero(e.datos.get("resume_enviado"))
        || e.vivo
    {
        return false;
    }
    match e.inicio {
        Some(inicio) if e.ahora > inicio => e.ahora - inicio > e.tope_s,
        _ => false,
    }
}

/// Is a request's session alive? A numeric session is a pid, checked with
/// `pid_vivo`. A named harness session (`ses_…`) cannot be probed here, so it
/// counts as alive (fail closed, as `core.records.sesion_viva` without a
/// port): a live dev is never declared stopped. No session, not alive.
pub fn sesion_viva(sesion: Option<&Value>, pid_vivo: impl Fn(i32) -> bool) -> bool {
    match sesion {
        Some(Value::Number(n)) => n
            .as_i64()
            .and_then(|p| i32::try_from(p).ok())
            .is_some_and(|p| p > 0 && pid_vivo(p)),
        Some(Value::String(s)) => !s.trim().is_empty(),
        _ => false,
    }
}

/// The `resume` reaction; `None` when it does not apply.
pub fn resume(e: &Entrada) -> Option<Resume> {
    let deps = dependencias(e.de);
    if let Some(espera) = e
        .datos
        .get("espera")
        .filter(|x| x.get("regla").and_then(Value::as_str) == Some(RESUME))
    {
        // Only wakes once the awaited dependency is no longer open.
        let de = espera
            .get("de")
            .and_then(Value::as_str)
            .filter(|d| !d.is_empty());
        return match (espera.get("tipo").and_then(Value::as_str), de) {
            (Some("ticket"), Some(de)) if !deps.iter().any(|d| d == de) => {
                Some(Resume::Retomar { de: de.to_string() })
            }
            _ => None,
        };
    }
    detenido(e).then(|| Resume::Esperar {
        de: deps.into_iter().next(),
    })
}

/// `reaccion.resume` bridge op: `{efecto: null|"retomar"|"esperar", tipo, de}`.
pub fn op_resume(payload: &Value) -> Result<Value, String> {
    let nulo = Value::Null;
    let numero = |clave: &str| {
        payload
            .get(clave)
            .and_then(Value::as_f64)
            .ok_or_else(|| format!("reaccion.resume: falta {clave}"))
    };
    let e = Entrada {
        datos: payload.get("datos").unwrap_or(&nulo),
        de: payload.get("de").unwrap_or(&nulo),
        vivo: payload.get("vivo").and_then(Value::as_bool).unwrap_or(true),
        inicio: payload.get("inicio").and_then(Value::as_f64),
        ahora: numero("ahora")?,
        tope_s: numero("tope_s")?,
    };
    Ok(match resume(&e) {
        None => json!({"efecto": null}),
        Some(Resume::Retomar { de }) => json!({"efecto": "retomar", "de": de}),
        Some(Resume::Esperar { de }) => {
            let tipo = if de.is_some() { "ticket" } else { "sin-causa" };
            json!({"efecto": "esperar", "tipo": tipo, "de": de})
        }
    })
}

/// A `queued` delivery with its commit: the early rules timed out under
/// load and the engine re-runs them (DELIVER-NATIVE-UNBLOCK C3). Only the
/// delivery's own receipt qualifies: without a commit there is nothing the
/// re-check could enqueue into the gate.
#[must_use]
pub fn revision_reglas(datos: &Value) -> bool {
    datos.get("status").and_then(Value::as_str) == Some("queued")
        && datos
            .get("commit")
            .and_then(Value::as_str)
            .is_some_and(|c| !c.is_empty())
}

/// Name of the rule that delivers a blocked request once its authorization
/// is granted (DELIVER-NATIVE-UNBLOCK C4).
pub const ENTREGA_AUTORIZADA: &str = "entrega_autorizada";

/// A `blocked` delivery waiting on an authorization: the dev is gone and the
/// engine delivers the head itself once the authorization for it is granted
/// (DELIVER-NATIVE-UNBLOCK C4). Only the delivery's own receipt qualifies:
/// without a commit there is nothing to deliver, and without the awaited
/// authorization type there is nothing to match the grant against.
#[must_use]
pub fn entrega_bloqueada(datos: &Value) -> bool {
    datos.get("status").and_then(Value::as_str) == Some("blocked")
        && datos
            .get("commit")
            .and_then(Value::as_str)
            .is_some_and(|c| !c.is_empty())
        && datos
            .get("espera_autorizacion")
            .and_then(Value::as_str)
            .is_some_and(|t| !t.is_empty())
}

/// A `launching` claim that never got a session (C3).
#[derive(Debug, Clone, Copy)]
pub struct Lanzamiento<'a> {
    /// The claim's `status` (`launching` while the launcher owns it).
    pub estado: &'a str,
    /// The claim's `session`, when the dev started.
    pub sesion: Option<&'a str>,
    /// Claim start (file mtime); `None` never expires.
    pub inicio: Option<f64>,
    pub ahora: f64,
    pub tope_s: f64,
}

/// The launch never got a session and the deadline passed: the request is
/// discarded with reason `launch failed`, one notice to its PM.
#[must_use]
pub fn lanzamiento_vencido(l: &Lanzamiento) -> bool {
    if l.estado != "launching" || l.sesion.is_some_and(|s| !s.is_empty()) {
        return false;
    }
    match l.inicio {
        Some(inicio) if l.ahora > inicio => l.ahora - inicio > l.tope_s,
        _ => false,
    }
}
