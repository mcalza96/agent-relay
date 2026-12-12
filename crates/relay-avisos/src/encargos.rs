//! Commitments (COMPROMISO C1): which messages open an `[encargo]`
//! obligation and what an open one triggers (pure; rows live in
//! `relay_log::encargos`).
//!
//! Every message that asks for action opens one (`abre`); system senders
//! never do unless they declare the object (their notices say "no se
//! responde"). An answer with `--re M-NNN` or the object's outcome closes
//! it, never the ack. The quiet clock runs from the last progress on the
//! object: one term of silence reminds the holder, two escalate to the
//! technical role, four to the owner, each once per quiet stretch
//! (idempotency keys carry the stretch). A `ticket:` commitment is quiet
//! only while nobody works on the ticket: a live attempt holds the clock.

use relay_log::encargos::Encargo;

use crate::ruteo::{es_sistema, etiqueta};

/// Term before the reminder; the escalations come at two and four terms.
pub const PLAZO_SECS: i64 = 30 * 60;

/// Pushes the dev rung sends before the dev's commitment closes and the
/// PM's takes over (COMPROMISO C3).
pub const N_DEV: u64 = 2;

/// Ladder terms of a project (`[compromiso]` in `proyecto.toml`, COMPROMISO
/// C3): the quiet term between pushes and how many times the dev rung
/// pushes. Absent table, today's values rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Compromiso {
    /// Seconds of quiet between two pushes of the same rung.
    pub plazo_secs: i64,
    /// Pushes the dev rung allows itself before escalating to the PM.
    pub n_dev: u64,
}

impl Default for Compromiso {
    fn default() -> Self {
        Self {
            plazo_secs: PLAZO_SECS,
            n_dev: N_DEV,
        }
    }
}

/// Whether the holder of a commitment can still be reached (COMPROMISO
/// C3): a finished dev or a mailbox no role or registered PM owns closes
/// instead of escalating to the owner in vain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Titular {
    /// Reachable: busy, queued, or a role/PM mailbox that exists.
    Existe,
    /// A dev holder whose session sits idle without delivering: the dev
    /// rung pushes it («terminaste sin entregar»).
    IdleSinEntrega,
    /// Nobody there: the dev ended for good, or the mailbox belongs to no
    /// role and no registered PM.
    Terminado,
}

/// Where a ticket stands, as the engine reads it (board, receipts, main).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Situacion {
    /// Integrated or dropped: the commitment is done, with this note.
    Hecho(String),
    /// Out of the holder's hands: an attempt is live (queued, launched, in
    /// gate, PR in review) or a decision parked it (`deferred`). The
    /// holder's clock waits.
    Fuera,
    /// Nothing moves it: the holder owes the next step.
    Espera,
}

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
/// `dev-<TICKET>--<PM>--<stamp>`, so what it asks for is about that ticket.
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

/// What a quiet commitment owes at `ahora` (epoch seconds).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paso {
    /// Still inside its term.
    Nada,
    /// Remind the holder.
    Recordar,
    /// Remind and escalate to the technical role.
    Escalar,
    /// Remind, escalate, and tell the owner.
    AlDueno,
}

/// Pure: the step for a commitment quiet since `quieto` (epoch seconds),
/// with the project's term `plazo_secs` (COMPROMISO C3).
#[must_use]
pub fn paso(quieto: i64, ahora: i64, plazo_secs: i64) -> Paso {
    let plazo = plazo_secs.max(1);
    let edad = ahora.saturating_sub(quieto);
    if edad >= 4 * plazo {
        Paso::AlDueno
    } else if edad >= 2 * plazo {
        Paso::Escalar
    } else if edad >= plazo {
        Paso::Recordar
    } else {
        Paso::Nada
    }
}

/// Idempotency key of one push (`sufijo` empty: the reminder) in the current
/// quiet stretch: progress opens a new stretch, so the ladder runs again.
/// Before any progress the key is the opening one, as it always was.
#[must_use]
pub fn clave(e: &Encargo, sufijo: &str) -> String {
    let mut base = format!("encargo:{}:{}", e.para, e.id);
    if let Some(p) = e.progreso_ts.as_deref() {
        base = format!("{base}@{p}");
    }
    if sufijo.is_empty() {
        base
    } else {
        format!("{base}:{sufijo}")
    }
}

/// The ticket a commitment is owed on by outcome
/// (`relay_log::encargos::por_resultado`).
#[must_use]
pub fn ticket_de(e: &Encargo) -> Option<&str> {
    relay_log::encargos::por_resultado(&e.para, &e.de, e.objeto.as_deref())
}

/// Push of the dev rung (COMPROMISO C3): the text
/// `reglas::turno_sin_entrega` used to send by resuming the harness
/// session, now a mailbox push in the commitments ladder. `hechas` is the
/// push number about to go out (1-based) of `n_dev`.
#[must_use]
pub fn empuje_dev(ticket: &str, hechas: i64, n_dev: u64) -> String {
    format!(
        "[encargo] Tu turno terminó sin entregar {ticket}. Si el trabajo está listo, \
         entrégalo ahora con `dev_worktree entregar` como dice tu prompt. Si algo \
         te traba, escríbelo en el reporte y entrega lo que tengas. \
         Reanudación {hechas} de {n_dev}."
    )
}

/// Reminder to the holder: names the id and what closes it.
///
/// A `ticket:` commitment closes only when the ticket is integrated or
/// dropped, so the reminder names the next step instead of an answer. A
/// person sender is otherwise answered with `--re M-NNN`. A system sender
/// takes no reply (`inbox send --to <sistema>` is refused), so its reminder
/// names the fact that closes the obligation instead and the blocker path
/// (`[bloqueo]` to the resolved PO mailbox citing the id).
#[must_use]
pub fn recordatorio(e: &Encargo, inbox: &str, po: &str) -> String {
    let bloqueo = format!(
        "`relay inbox send {inbox} --to {po} --from {para} --re {id} \"[bloqueo] ...\"`",
        id = e.id,
        para = e.para,
    );
    if let Some(ticket) = ticket_de(e) {
        return format!(
            "[encargo] {id}: el ticket {ticket} sigue sin integrarse y nadie lo está trabajando \
             (lo debes desde {ts}, sin avance desde {quieto}). Lánzalo, recórtalo, o márcalo \
             dropped con motivo (`relay status marcar`). Se cierra solo cuando entre a main o \
             quede dropped; responder no lo cierra. Si te traba otro, avisa al PO: {bloqueo}.",
            id = e.id,
            ts = e.abierta_ts,
            quieto = e.quieto_desde(),
        );
    }
    if es_sistema(&e.de) {
        return format!(
            "[encargo] {id} de {de} sigue abierto desde {ts}. No se cierra respondiendo: \
             se cierra cuando la PR registre un head nuevo, se mergee o se cierre. \
             Si te traba, avisa al PO: {bloqueo}. El ack no lo cierra; escribirlo en tu turno \
             tampoco.",
            id = e.id,
            de = e.de,
            ts = e.abierta_ts,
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

/// What the holder failed to do, for an escalation line.
fn falta(e: &Encargo) -> String {
    match ticket_de(e) {
        Some(ticket) => format!(
            "no mueve el ticket {ticket} desde {} ({}, abierto {})",
            e.quieto_desde(),
            e.id,
            e.abierta_ts
        ),
        None => format!(
            "no respondió {} de {} (abierto desde {})",
            e.id, e.de, e.abierta_ts
        ),
    }
}

/// Escalation to the owner: the technical role's own obligation, or anyone's
/// after four quiet terms.
#[must_use]
pub fn escalamiento_al_dueno(e: &Encargo) -> String {
    format!("[al-dueño] obligación vencida: {} {}.", e.para, falta(e))
}

/// Escalation to the technical role.
#[must_use]
pub fn escalamiento(e: &Encargo, plazo_secs: i64) -> String {
    format!(
        "[bloqueo] {} {} (recordado a los {} min). Revisa su sesión y decide: \
         relanzar, recortar, reasignar o retirar.",
        e.para,
        falta(e),
        plazo_secs / 60,
    )
}
