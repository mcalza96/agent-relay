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
    /// Signs of life beyond the receipt's commit: a commit on the request's
    /// branch not delivered yet, a live `entregar` of the pedido or recent
    /// worktree writes. A dev showing them is working, not stopped.
    pub actividad: bool,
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
        // Un commit sin entregar o un `entregar` vivo no es «detenido».
        || e.actividad
    {
        return false;
    }
    match e.inicio {
        Some(inicio) if e.ahora > inicio => e.ahora - inicio > e.tope_s,
        _ => false,
    }
}

/// The liveness answer of [`viveza_de`], the one owner of "does this dev
/// live?" (VIVEZA-INACTIVA-NO-ES-MUERTA).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Viveza {
    /// The agent reported itself and that process still runs, the harness
    /// runs this session right now, or its idle session still has the dev
    /// process the launch recorded running.
    Viva,
    /// Archived, missing, empty or absent; the agent reported its session
    /// ended; or idle with its recorded process gone: nobody works there.
    Muerta,
    /// Nobody could tell: keep fail-closed (it counts for the quota) and
    /// say why (ESTADO-POR-HOOKS).
    NoConsultable(Razon),
}

/// Why a life could not be verified, as `relay estado` shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Razon {
    /// No hook report, no session store for its harness and no recorded
    /// dev process.
    SinReporte,
    /// The session store exists for its harness but did not answer, and no
    /// recorded dev process fills in.
    TiendaMuda,
}

impl Razon {
    /// The stable word of the reason.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SinReporte => "sin-reporte",
            Self::TiendaMuda => "tienda-sin-respuesta",
        }
    }
}

/// What the session's own harness says, before the recorded process is
/// consulted. Private: only [`viveza_de`] turns it into an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lectura {
    /// A turn runs (`ocupada`), or a numeric session whose pid lives.
    Ocupada,
    /// The store keeps the session, its turn closed (`inactiva`).
    Inactiva,
    /// Archived, missing, empty or absent.
    Muerta,
    /// No port for this harness, or the port could not answer.
    NoConsultable(Razon),
}

/// What the agent's own report says (ESTADO-POR-HOOKS).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reporte {
    /// A turn is held: working, or waiting on its user.
    Ocupado,
    /// Between turns.
    Ocioso,
    /// The session is over: terminal, trusted without its process.
    Terminado,
}

/// The agent's own report of `sesion` (ESTADO-POR-HOOKS), when it counts:
/// `ended` is terminal; the other states only while the reporting process
/// (same pid, same start time) still runs. A report whose process is gone,
/// or that named none, proves nothing and reads `None`.
pub(crate) fn reportada(
    sesion: Option<&Value>,
    puerto: Option<&dyn crate::lanzador::encolar::Puerto>,
    sigue: &impl Fn(u32, u64) -> bool,
) -> Option<Reporte> {
    let sid = sesion?.as_str().map(str::trim).filter(|s| !s.is_empty())?;
    let r = puerto?.reporte(sid)?;
    if r.estado == "ended" {
        return Some(Reporte::Terminado);
    }
    let (pid, desde) = r.proceso?;
    sigue(pid, desde).then(|| {
        if r.estado == "idle" {
            Reporte::Ocioso
        } else {
            Reporte::Ocupado
        }
    })
}

/// The harness reading of `sesion`. A numeric session is a pid, checked
/// with `pid_vivo`. A named session is asked to the harness port (the one
/// the launcher uses, `Puerto::estado`), never to the shape of the datum.
/// `harness` is the record's harness; whether the session store observes
/// it is the port's answer ([`relay_harness::fabrica::tienda_observa`]),
/// so any other harness reads `NoConsultable`, never `Muerta`.
fn lectura(
    sesion: Option<&Value>,
    harness: Option<&str>,
    puerto: Option<&dyn crate::lanzador::encolar::Puerto>,
    pid_vivo: impl Fn(i32) -> bool,
) -> Lectura {
    match sesion {
        Some(Value::Number(n)) => {
            let viva = n
                .as_i64()
                .and_then(|p| i32::try_from(p).ok())
                .is_some_and(|p| p > 0 && pid_vivo(p));
            if viva {
                Lectura::Ocupada
            } else {
                Lectura::Muerta
            }
        }
        Some(Value::String(s)) if !s.trim().is_empty() => {
            let sid = s.trim();
            if !relay_harness::fabrica::tienda_observa(harness, sid) {
                return Lectura::NoConsultable(Razon::SinReporte);
            }
            let Some(p) = puerto else {
                return Lectura::NoConsultable(Razon::TiendaMuda);
            };
            match p.estado(sid) {
                Some("ocupada") => Lectura::Ocupada,
                Some("inactiva") => Lectura::Inactiva,
                Some(_) => Lectura::Muerta,
                None => Lectura::NoConsultable(Razon::TiendaMuda),
            }
        }
        _ => Lectura::Muerta,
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

/// The one liveness question (VIVEZA-INACTIVA-NO-ES-MUERTA): does the dev of
/// this launch record (receipt, launch entry or worktree marker) live?
///
/// - First the agent's own word (ESTADO-POR-HOOKS): a hook report whose
///   process still runs is `Viva`, working or idle, with no store read and
///   no process scan; a terminal `ended` report is `Muerta` even if the
///   process it named still runs (a supervisor can outlive the session). A
///   report whose process is gone proves nothing: the evidence below
///   answers.
/// - A running turn lives (a wake-resumed turn runs in the harness
///   server, with no process of its own; the store's orphan rule already
///   reads a busy session without any run as idle).
/// - An idle session lives while the dev process the launch recorded
///   (`sigue(pid, inicio)`) still runs: the CLI keeps the turn closed
///   while it waits on a background command. With that process
///   gone, or without a record (older receipts, markers), it is `Muerta`.
/// - Archived, missing or empty is `Muerta`.
/// - A harness that cannot be asked (no session store) is answered by the
///   recorded process; without one it stays `NoConsultable` with its
///   reason (fail closed).
///
/// No caller keeps its own exception: every reader of dev life comes here.
pub fn viveza_de(
    datos: &Value,
    puerto: Option<&dyn crate::lanzador::encolar::Puerto>,
    pid_vivo: impl Fn(i32) -> bool,
    sigue: impl Fn(u32, u64) -> bool,
) -> Viveza {
    match reportada(datos.get("session"), puerto, &sigue) {
        Some(Reporte::Terminado) => return Viveza::Muerta,
        Some(_) => return Viveza::Viva,
        None => {}
    }
    let proceso = || proceso_dev(datos).map(|(pid, desde)| sigue(pid, desde));
    match lectura(
        datos.get("session"),
        datos.get("harness").and_then(Value::as_str),
        puerto,
        pid_vivo,
    ) {
        Lectura::Ocupada => Viveza::Viva,
        Lectura::Muerta => Viveza::Muerta,
        Lectura::Inactiva => match proceso() {
            Some(true) => Viveza::Viva,
            _ => Viveza::Muerta,
        },
        Lectura::NoConsultable(razon) => match proceso() {
            Some(true) => Viveza::Viva,
            Some(false) => Viveza::Muerta,
            None => Viveza::NoConsultable(razon),
        },
    }
}

/// Whether the session of this record sits between turns. Not a liveness
/// answer (that is [`viveza_de`]): the delivered-dev closure
/// (DEV-VIDA-INTENTO point 2) stops a live dev only when this holds, and
/// waits while a turn runs.
///
/// - The terminal `ended` report is idle; a held turn (`working`,
///   `waiting`) is not.
/// - An `idle` report alone is not enough: it may be older than the running
///   turn, since a harness may report the end of a turn and not its start. The
///   harness store must show no open turn either; a store that cannot
///   answer is not idle. A harness without a store has only its report.
/// - Without a report, only the store's `inactiva` is idle.
pub fn ociosa(datos: &Value, puerto: Option<&dyn crate::lanzador::encolar::Puerto>) -> bool {
    let reporte = reportada(datos.get("session"), puerto, &relay_core::proceso::sigue);
    match reporte {
        Some(Reporte::Ocupado) => return false,
        Some(Reporte::Terminado) => return true,
        Some(Reporte::Ocioso) | None => {}
    }
    match lectura(
        datos.get("session"),
        datos.get("harness").and_then(Value::as_str),
        puerto,
        |_| false,
    ) {
        Lectura::Inactiva => true,
        Lectura::Muerta | Lectura::NoConsultable(Razon::SinReporte) => reporte.is_some(),
        Lectura::Ocupada | Lectura::NoConsultable(Razon::TiendaMuda) => false,
    }
}

/// Whether the dev of this record is working now: alive ([`viveza_de`]) and
/// not between turns ([`ociosa`]). A life or a turn nobody can verify counts
/// as working (fail closed). The panel and the load sample count devs here.
#[must_use]
pub fn trabajando(datos: &Value, puerto: Option<&dyn crate::lanzador::encolar::Puerto>) -> bool {
    viveza_de(
        datos,
        puerto,
        relay_core::proceso::viva,
        relay_core::proceso::sigue,
    ) != Viveza::Muerta
        && !ociosa(datos, puerto)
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
