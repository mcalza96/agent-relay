//! EVENTOS-T1e: which messages open an `[encargo]` obligation and what an
//! open one triggers (pure; rows live in `relay_log::encargos`).
//!
//! An `[encargo]` from a person or role to a PM mailbox opens it; system
//! senders never do (their notices say "no se responde"). Only an answer
//! with `--re M-NNN` closes it, never the ack. One term after opening the PM
//! gets a reminder; one more term and it escalates to the technical role,
//! each once (idempotency keys, like `obligaciones`).

use relay_log::encargos::Encargo;

use crate::ruteo::{es_sistema, etiqueta};

/// Term before the reminder, and again before the escalation (30 min, the
/// same as an unanswered review in `obligaciones::plazo_secs`).
pub const PLAZO_SECS: i64 = 30 * 60;

/// Whether delivering `texto` from `de` to `para` opens an obligation: an
/// `[encargo]` to a PM mailbox from a person, or (S1) from a system sender
/// that declared the object whose event fulfils it (`con_objeto`). A system
/// `[encargo]` without an object stays informational.
#[must_use]
pub fn abre(texto: &str, de: &str, para: &str, con_objeto: bool) -> bool {
    etiqueta(texto) == "encargo" && para.starts_with("PM-") && (con_objeto || !es_sistema(de))
}

/// What an open `[encargo]` owes at `ahora` (epoch seconds).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paso {
    /// Still inside its term.
    Nada,
    /// Remind the PM.
    Recordar,
    /// Remind the PM and escalate to the technical role.
    Escalar,
}

/// Pure: the step for an obligation opened at `abierta` (epoch seconds).
#[must_use]
pub fn paso(abierta: i64, ahora: i64) -> Paso {
    let edad = ahora.saturating_sub(abierta);
    if edad >= 2 * PLAZO_SECS {
        Paso::Escalar
    } else if edad >= PLAZO_SECS {
        Paso::Recordar
    } else {
        Paso::Nada
    }
}

/// Idempotency key of the reminder (`sufijo` empty) or the escalation.
#[must_use]
pub fn clave(e: &Encargo, sufijo: &str) -> String {
    let base = format!("encargo:{}:{}", e.para, e.id);
    if sufijo.is_empty() {
        base
    } else {
        format!("{base}:{sufijo}")
    }
}

/// Reminder to the PM: names the id and the one command that closes it.
#[must_use]
pub fn recordatorio(e: &Encargo, inbox: &str) -> String {
    format!(
        "[encargo] {id} de {de} sigue abierto desde {ts}. Hazlo y responde, o di qué te \
         traba: `relay inbox send {inbox} --to {de} --from {para} --re {id} \"[respuesta] ...\"` \
         (o \"[bloqueo] ...\"). El ack no lo cierra; escribirlo en tu turno tampoco.",
        id = e.id,
        de = e.de,
        ts = e.abierta_ts,
        para = e.para,
    )
}

/// Escalation to the technical role.
#[must_use]
pub fn escalamiento(e: &Encargo) -> String {
    format!(
        "[bloqueo] {para} no respondió {id} de {de} (abierto desde {ts}, recordado a los {min} \
         min). Revisa su sesión.",
        para = e.para,
        id = e.id,
        de = e.de,
        ts = e.abierta_ts,
        min = PLAZO_SECS / 60,
    )
}
