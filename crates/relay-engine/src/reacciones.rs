//! RUST-65: engine reactions as pure decisions over one receipt.
//!
//! Each reaction reads the receipt (`datos`), the open dependencies the
//! caller resolved and the evidence the bridge gathered (live session,
//! launch epoch, now, threshold), and returns the effect to apply. The
//! effects themselves (projecting the receipt, the notice) stay in the
//! Python rule, which only executes what this module decides.
#![forbid(unsafe_code)]

use serde_json::Value;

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

/// Liveness of a request's session for retiring its worktree: the harness
/// is running that session right now. A numeric session is a pid, checked
/// with `pid_vivo` (as before). A named session is asked to the harness
/// port — the same one the launcher uses to see whether a dev runs
/// (`Puerto::estado` in `lanzador/encolar.rs`) — never to the shape of
/// the datum: only `ocupada` counts as alive, `inactiva`/`muerta` do
/// not. `harness` is the entry's harness (`""`/missing is the opencode
/// default): the port only observes the opencode harness (`ses_…` ids),
/// so any other harness — or a sid that is not of the opencode shape
/// (a claude/codex uuid) — reads `NoConsultable`, never `Muerta` (a
/// claude dev would otherwise read dead while still running, and the
/// motor would retire its live worktree). When the port cannot answer
/// (`None`), the session is `NoConsultable`: the caller keeps the
/// worktree fail-closed and names the reason `harness no consultable`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Viveza {
    /// The harness runs this session right now (or the pid lives).
    Viva,
    /// Idle, archived, missing, empty or absent: nobody works there.
    Muerta,
    /// The harness could not be asked: keep fail-closed, say why.
    NoConsultable,
}

/// The one liveness question for resources and the launcher: is this
/// session running right now? `puerto` is the opencode harness port
/// (`None` when there is no port to ask, e.g. in a pure unit context).
pub fn viveza(
    sesion: Option<&Value>,
    harness: Option<&str>,
    puerto: Option<&dyn crate::lanzador::encolar::Puerto>,
    pid_vivo: impl Fn(i32) -> bool,
) -> Viveza {
    match sesion {
        Some(Value::Number(n)) => {
            let viva = n
                .as_i64()
                .and_then(|p| i32::try_from(p).ok())
                .is_some_and(|p| p > 0 && pid_vivo(p));
            if viva {
                Viveza::Viva
            } else {
                Viveza::Muerta
            }
        }
        Some(Value::String(s)) if !s.trim().is_empty() => {
            let sid = s.trim();
            let opencode = matches!(harness.map(str::trim), None | Some("") | Some("opencode"));
            if !opencode || !relay_harness::lanzar_opencode::es_sesion_opencode(sid) {
                return Viveza::NoConsultable;
            }
            let Some(p) = puerto else {
                return Viveza::NoConsultable;
            };
            match p.estado(sid) {
                Some("ocupada") => Viveza::Viva,
                Some(_) => Viveza::Muerta,
                None => Viveza::NoConsultable,
            }
        }
        _ => Viveza::Muerta,
    }
}

/// The dev process a launch recorded (`dev: {pid, inicio}`, written by
/// `lanzador::registrar` for every harness); `None` for older receipts.
#[must_use]
pub fn proceso_dev(datos: &Value) -> Option<(u32, u64)> {
    let d = datos.get("dev")?;
    let pid = u32::try_from(d.get("pid")?.as_u64()?).ok()?;
    Some((pid, d.get("inicio")?.as_u64()?))
}

/// [`viveza`] of a launch record (receipt or launch entry): the harness
/// answers first; when it cannot (`NoConsultable`: any harness without a
/// session reader, e.g. claude or grok), the dev process the launch
/// recorded answers through `sigue(pid, inicio)`. A fact of the launch,
/// not a harness name: every CLI dev is a process relay started.
pub fn viveza_de(
    datos: &Value,
    puerto: Option<&dyn crate::lanzador::encolar::Puerto>,
    pid_vivo: impl Fn(i32) -> bool,
    sigue: impl Fn(u32, u64) -> bool,
) -> Viveza {
    match viveza(
        datos.get("session"),
        datos.get("harness").and_then(Value::as_str),
        puerto,
        pid_vivo,
    ) {
        Viveza::NoConsultable => match proceso_dev(datos) {
            Some((pid, desde)) if sigue(pid, desde) => Viveza::Viva,
            Some(_) => Viveza::Muerta,
            None => Viveza::NoConsultable,
        },
        v => v,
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
