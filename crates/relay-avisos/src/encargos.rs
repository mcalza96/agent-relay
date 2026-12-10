//! EVENTOS-T1e: which messages open an `[encargo]` obligation and what an
//! open one triggers (pure; rows live in `relay_log::encargos`).
//!
//! Every message that asks for action opens one (`abre`); system senders
//! never do unless they declare the object (their notices say "no se
//! responde"). An answer with `--re M-NNN` or an event on the object closes
//! it, never the ack. One term after opening the PM
//! gets a reminder; one more term and it escalates to the technical role,
//! each once (idempotency keys, like `obligaciones`).

use relay_log::encargos::Encargo;

use crate::ruteo::{es_sistema, etiqueta};

/// Term before the reminder, and again before the escalation (30 min, the
/// same as an unanswered review in `obligaciones::plazo_secs`).
pub const PLAZO_SECS: i64 = 30 * 60;

/// Whether delivering `texto` from `de` to `para` opens an obligation
/// (OBLIGATIONS-ONE-STORE: every message that asks for action is a row in
/// `eventos.db`, never a pattern over mailbox text):
/// - an `[encargo]` to a PM mailbox, from a person, or (S1) from a system
///   sender that declared the object whose event fulfils it (`con_objeto`);
/// - a `[bloqueo]` from a person (a dev, a PM, the PO);
/// - a `[decisión]` from a PM to a mailbox that is not a PM (a question to the
///   PO). The PO's `[decisión]` to a PM is a directive and opens nothing.
#[must_use]
pub fn abre(texto: &str, de: &str, para: &str, con_objeto: bool) -> bool {
    if de == para {
        return false;
    }
    let persona = !es_sistema(de);
    match etiqueta(texto).as_str() {
        "encargo" => para.starts_with("PM-") && (con_objeto || persona),
        "bloqueo" => persona,
        "decisión" | "decision" => persona && de.starts_with("PM-") && !para.starts_with("PM-"),
        _ => false,
    }
}

/// The object a sender implies when it declares none: a dev session is named
/// `dev-<TICKET>` (a rework may add `-R<n>`) or after the whole request,
/// `dev-<TICKET>--<PM>--<stamp>`, so what it asks for is about that ticket and ends when the ticket's request moves (relaunched,
/// delivered, discarded).
#[must_use]
pub fn objeto_implicito(de: &str) -> Option<String> {
    let ticket = de.strip_prefix("dev-")?;
    let ticket = ticket.split("--").next().unwrap_or(ticket);
    let ticket = match ticket.rsplit_once("-R") {
        Some((base, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => base,
        _ => ticket,
    };
    let objeto = format!("ticket:{ticket}");
    relay_log::encargos::objeto_valido(&objeto).then_some(objeto)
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

/// Reminder to the PM: names the id and what closes it.
///
/// A person sender is answered with `--re M-NNN`. A system sender takes no
/// reply (`inbox send --to <sistema>` is refused), so its reminder names the
/// fact that closes the obligation instead — a new head registered on the
/// PR, the merge, or the closed PR — and the blocker path (`[bloqueo]` to
/// the resolved PO mailbox citing the id, never a literal `PO.md` nobody
/// reads).
#[must_use]
pub fn recordatorio(e: &Encargo, inbox: &str, po: &str) -> String {
    if es_sistema(&e.de) {
        return format!(
            "[encargo] {id} de {de} sigue abierto desde {ts}. No se cierra respondiendo: \
             se cierra cuando la PR registre un head nuevo, se mergee o se cierre. \
             Si te traba, avisa al PO: `relay inbox send {inbox} --to {po} --from {para} --re {id} \
             \"[bloqueo] ...\"`. El ack no lo cierra; escribirlo en tu turno tampoco.",
            id = e.id,
            de = e.de,
            ts = e.abierta_ts,
            para = e.para,
        );
    }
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

/// Escalation of an obligation the technical role itself owes: it goes to
/// the owner, never back to the same mailbox as a `[bloqueo]`.
#[must_use]
pub fn escalamiento_al_dueno(e: &Encargo) -> String {
    format!(
        "[al-dueño] obligación vencida: {para} no respondió {id} de {de} (abierto desde {ts}).",
        para = e.para,
        id = e.id,
        de = e.de,
        ts = e.abierta_ts,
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
