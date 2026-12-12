//! Commitments (COMPROMISO C1): which messages open an `[encargo]`
//! obligation and what an open one triggers (pure; rows live in
//! `relay_log::compromiso`).
//!
//! Every message that asks for action opens one (`abre`); system senders
//! never do unless they declare the object (their notices say "no se
//! responde"). An answer with `--re M-NNN` or the object's outcome closes
//! it, never the ack. The quiet clock runs from the last progress on the
//! object: one term of silence reminds the holder, two escalate to the
//! technical role, four to the owner, each once per quiet stretch
//! (idempotency keys carry the stretch). A `ticket:` commitment is quiet
//! only while nobody works on the ticket: a live attempt holds the clock.

use relay_log::compromiso::Encargo;

use crate::ruteo::{es_sistema, etiqueta};

/// Term before the reminder; the escalations come at two and four terms.
pub const PLAZO_SECS: i64 = 30 * 60;

/// Pushes the dev rung sends before the dev's commitment closes and the
/// PM's takes over (COMPROMISO C3).
pub const N_DEV: u64 = 2;

/// Identical fingerprint pushes with no progress before the pass climbs
/// one rung (COMPROMISO C4).
pub const N_ARRIBA: u64 = 3;

/// Ladder terms of a project (`[compromiso]` in `proyecto.toml`, COMPROMISO
/// C3/C4): the quiet term between pushes, how many times the dev rung
/// pushes, and how many identical pushes climb one rung. Absent table,
/// today's values rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Compromiso {
    /// Seconds of quiet between two pushes of the same rung.
    pub plazo_secs: i64,
    /// Pushes the dev rung allows itself before escalating to the PM.
    pub n_dev: u64,
    /// Same-fingerprint pushes that climb one rung instead of repeating.
    pub n_arriba: u64,
}

impl Default for Compromiso {
    fn default() -> Self {
        Self {
            plazo_secs: PLAZO_SECS,
            n_dev: N_DEV,
            n_arriba: N_ARRIBA,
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

/// One producer ensuring an object's commitment (COMPROMISO C4): the
/// object's commitment for `holder`, opened by `sender` under `message_id`
/// if the holder owes nothing on it yet, with `facts` merged into the row.
pub struct EnsureRequest<'a> {
    /// Mailbox that owes the outcome.
    pub holder: &'a str,
    /// Message id the row is keyed by when it opens (a delivered notice,
    /// or a synthetic id when the producer sends none).
    pub message_id: &'a str,
    /// Who asked (`por`).
    pub sender: &'a str,
    /// Opening instant, as the mailbox stamps it.
    pub when: &'a str,
    /// The owed object (`ticket:<ID>` or `pr:[<repo>#]<N>[@<head>]`).
    pub object: &'a str,
    /// Origin tag stored on a newly opened row (may be empty).
    pub origin: &'a str,
    /// Producer facts merged into the row for `siguiente`.
    pub facts: &'a crate::siguiente::Hechos,
}

/// What [`asegurar_compromiso`] left open: the row, and whether it is new.
pub struct Asegurado {
    pub encargo: Encargo,
    /// True when this call opened the row (the producer may notify now);
    /// false when the holder already owed the object (merge only).
    pub is_new: bool,
}

/// The single point where producers open commitments (COMPROMISO C4):
/// ensure `holder` owes `object`, merge `facts` into the row, and report
/// whether the row is new. Refuses object-less or malformed objects, so no
/// producer can open a row nobody closes by outcome. (`inbox send` keeps
/// its own `abrir` for user `[encargo]`/`[bloqueo]` messages.)
pub fn asegurar_compromiso(
    base: &rusqlite::Connection,
    req: &EnsureRequest<'_>,
) -> Result<Asegurado, crate::Error> {
    asegurar(base, req, None)
}

/// Like [`asegurar_compromiso`], stamping the generating mandate
/// (`raiz` = `MD-N`, COMPROMISO-C2) on the row it leaves open: a mandate
/// that ensures a commitment another producer opened still records which
/// mandate covers the ticket.
pub fn asegurar_con_raiz(
    base: &rusqlite::Connection,
    req: &EnsureRequest<'_>,
    raiz: &str,
) -> Result<Asegurado, crate::Error> {
    asegurar(base, req, Some(raiz))
}

/// Stamp `root` on `row` when it does not carry it yet, and re-read the row.
fn estampar_raiz(
    base: &rusqlite::Connection,
    row: &Encargo,
    root: Option<&str>,
) -> Result<Encargo, crate::Error> {
    match root {
        Some(raiz) if row.raiz.as_deref() != Some(raiz) => {
            relay_log::compromiso::fijar_raiz(base, row, raiz)?;
            Ok(relay_log::compromiso::obtener(base, &row.para, &row.id)?
                .unwrap_or_else(|| row.clone()))
        }
        _ => Ok(row.clone()),
    }
}

fn asegurar(
    base: &rusqlite::Connection,
    req: &EnsureRequest<'_>,
    root: Option<&str>,
) -> Result<Asegurado, crate::Error> {
    if !relay_log::compromiso::objeto_valido(req.object) {
        return Err(crate::Error::Drenaje(format!(
            "object refused (a producer never opens object-less commitments): {}",
            req.object
        )));
    }
    if let Some(existing) = relay_log::compromiso::abierta_en(base, req.holder, req.object)? {
        if !req.facts.vacio() {
            let mut merged = crate::siguiente::hechos_de(&existing);
            merged.merge(req.facts);
            let json =
                serde_json::to_string(&merged).map_err(|e| crate::Error::Drenaje(e.to_string()))?;
            relay_log::compromiso::fijar_hechos(base, &existing, &json)?;
            let refreshed =
                relay_log::compromiso::obtener(base, req.holder, &existing.id)?.unwrap_or(existing);
            let refreshed = estampar_raiz(base, &refreshed, root)?;
            return Ok(Asegurado {
                encargo: refreshed,
                is_new: false,
            });
        }
        let existing = estampar_raiz(base, &existing, root)?;
        return Ok(Asegurado {
            encargo: existing,
            is_new: false,
        });
    }
    if req.message_id.is_empty() {
        return Err(crate::Error::Drenaje(
            "no message id to open the commitment with".to_string(),
        ));
    }
    // Open under the caller's message id; when that key already stands on
    // a closed row (a board row deferred and reactivated inside the same
    // pass stamp, COMPROMISO-C2), the insert is ignored and the ensured
    // row must reopen under a fresh key instead of vanishing.
    let mut candidate = req.message_id.to_string();
    let opened = loop {
        relay_log::compromiso::abrir(
            base,
            req.holder,
            &candidate,
            req.sender,
            req.when,
            Some(req.object),
        )?;
        if let Some(opened) = relay_log::compromiso::abierta_en(base, req.holder, req.object)?
            .or_else(|| {
                relay_log::compromiso::obtener(base, req.holder, &candidate)
                    .ok()
                    .flatten()
            })
        {
            break opened;
        }
        match candidate.rsplit_once('#') {
            Some((stem, n)) if n.parse::<u32>().is_ok() => {
                candidate = format!("{stem}#{}", n.parse::<u32>().unwrap_or(1) + 1);
            }
            _ => candidate = format!("{candidate}#2"),
        }
        if candidate.len() > req.message_id.len() + 4 {
            return Err(crate::Error::Drenaje(format!(
                "ensured commitment vanished for {} on {}",
                req.holder, req.object
            )));
        }
    };
    if !req.facts.vacio() {
        let json =
            serde_json::to_string(req.facts).map_err(|e| crate::Error::Drenaje(e.to_string()))?;
        relay_log::compromiso::fijar_hechos(base, &opened, &json)?;
    }
    if !req.origin.is_empty() {
        base.execute(
            "UPDATE compromiso SET origen = ?3 WHERE para = ?1 AND id = ?2",
            rusqlite::params![opened.para, opened.id, req.origin],
        )?;
    }
    let refreshed = relay_log::compromiso::obtener(base, req.holder, &opened.id)?.unwrap_or(opened);
    let is_new = refreshed.id == candidate;
    let refreshed = estampar_raiz(base, &refreshed, root)?;
    Ok(Asegurado {
        encargo: refreshed,
        is_new,
    })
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
    relay_log::compromiso::objeto_valido(&objeto).then_some(objeto)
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
/// (`relay_log::compromiso::por_resultado`).
#[must_use]
pub fn ticket_de(e: &Encargo) -> Option<&str> {
    relay_log::compromiso::por_resultado(&e.para, &e.de, e.objeto.as_deref())
}

/// Push of the dev rung (COMPROMISO C3), rendered by
/// [`crate::siguiente`] (COMPROMISO C4). `hechas` is the push number about
/// to go out (1-based) of `n_dev`.
#[must_use]
pub fn empuje_dev(ticket: &str, hechas: i64, n_dev: u64) -> String {
    let accion = crate::siguiente::Accion::DevIdlePush {
        ticket: ticket.to_string(),
        done: hechas,
        of: n_dev,
    };
    // The dev-push text reads only the action, never the row.
    let fila = Encargo {
        para: String::new(),
        id: String::new(),
        de: String::new(),
        abierta_ts: String::new(),
        objeto: Some(format!("ticket:{ticket}")),
        desde: 0,
        head: None,
        progreso_ts: None,
        empujes: 0,
        hechos: None,
        huella: None,
        huella_n: 0,
        huella_ts: None,
        raiz: None,
    };
    crate::siguiente::texto(&accion, &fila, "", "")
}

/// Reminder to the holder: the next action [`crate::siguiente`] derives
/// from the row's merged producer facts (COMPROMISO C4). A `ticket:`
/// commitment closes only on its outcome, so its action names the next
/// step instead of an answer; a system sender takes no reply, so its
/// action names the fact that closes the obligation and the blocker path.
#[must_use]
pub fn recordatorio(e: &Encargo, inbox: &str, po: &str) -> String {
    let hechos = crate::siguiente::hechos_de(e);
    let accion = crate::siguiente::siguiente(e.objeto.as_deref(), &hechos);
    crate::siguiente::texto(&accion, e, inbox, po)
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

/// Escalation to the technical role: what the holder failed to do, the
/// next action itself (COMPROMISO C4), and the decision it owes.
#[must_use]
pub fn escalamiento(e: &Encargo, plazo_secs: i64, accion_texto: &str) -> String {
    format!(
        "[bloqueo] {} {} (recordado a los {} min). {} Revisa su sesión y decide: \
         relanzar, recortar, reasignar o retirar.",
        e.para,
        falta(e),
        plazo_secs / 60,
        accion_texto,
    )
}
