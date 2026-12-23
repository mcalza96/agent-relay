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
//! (idempotency keys carry the stretch); a holder that already is the
//! technical role or the PO skips the technical rung and goes straight to
//! the owner. A `ticket:` commitment is quiet
//! only while nobody works on the ticket: a live attempt holds the clock.

use relay_log::compromiso::Encargo;
use relay_notify::format::is_system_sender;

use crate::ruteo::etiqueta;

/// Term before the reminder; the escalations come at two and four terms.
pub use relay_log::compromiso::PLAZO_SECS;

/// Terms the dev rung finds its dev idle before the dev's commitment closes
/// and the supervisor's takes over (COMPROMISO C3).
pub const N_DEV: u64 = 2;

/// Identical fingerprint pushes with no progress before the pass climbs
/// one rung (COMPROMISO C4).
pub const N_ARRIBA: u64 = 3;

/// Ladder terms of a project (`[compromiso]` in `proyecto.toml`, COMPROMISO
/// C3/C4): the quiet term between pushes, how many idle terms the
/// dev rung waits, and how many identical pushes climb one rung. Absent table,
/// today's values rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Compromiso {
    /// Seconds of quiet between two pushes of the same rung.
    pub plazo_secs: i64,
    /// Idle terms the dev rung waits before handing over to the supervisor.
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

/// Life of the supervisor session, as ESTADO-POR-HOOKS reports it
/// (`estado_agente`): the ladder reads it before waiting for the owner term.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VidaSupervisor {
    /// The reported process still runs (or a running turn is observed).
    Viva,
    /// The session reported its end: nobody holds the supervisor mailbox.
    Terminada,
    /// No report, or a report that proves nothing: waits the owner term
    /// like a live supervisor; only a proven-dead one is not waited for.
    NoVerificable,
}

/// The supervisor's terms for the commitments pass
/// (epic-supervisor-unico): how long an unanswered escalation waits for the
/// supervisor before the owner hears it, and whether the supervisor lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Supervisor {
    /// Seconds from the escalation's quiet clock to the owner notice.
    pub dueno_secs: i64,
    /// Life of the supervisor session.
    pub vida: VidaSupervisor,
}

impl Default for Supervisor {
    fn default() -> Self {
        Self {
            dueno_secs: PLAZO_SECS,
            vida: VidaSupervisor::NoVerificable,
        }
    }
}

/// Whether `e` is the commitment an `Escalated` notice opened: the
/// supervisor's single obligation on the order (`pedido:<id>`), the one
/// row whose ladder skips the technical rung and goes to the owner.
#[must_use]
pub fn es_escalamiento(e: &Encargo) -> bool {
    e.objeto
        .as_deref()
        .is_some_and(|o| o.starts_with("pedido:"))
}

/// Whether the holder of a commitment can still be reached (COMPROMISO
/// C3): a finished dev or a mailbox no role or registered PM owns closes
/// instead of escalating to the owner in vain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Titular {
    /// Reachable: busy, queued, or a role/PM mailbox that exists.
    Existe,
    /// A dev holder whose session sits idle without delivering: the dev
    /// rung counts its terms and then hands over to the supervisor.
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
/// if nobody owes the object yet (else handed over or merged, see
/// [`asegurar_compromiso`]), with `facts` merged into the row.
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
    /// True when this call opened the row or handed it to this holder or
    /// head (the producer may notify now); false when the row stayed as it
    /// was (merge only).
    pub is_new: bool,
}

/// The single point where producers open commitments (COMPROMISO C4):
/// ensure `object` is owed, merge `facts` into the row, and report
/// whether the row is new. One open row per object
/// (COMPROMISO-UNO-POR-OBJETO, the head is not part of the identity): when
/// one is open, the ensure hands it to `holder` (and to the object's head)
/// when the ladder lets it climb (see `toma`), else merges into it as it
/// stands. Refuses object-less or malformed objects, so no producer can
/// open a row nobody closes by outcome. (`inbox send` keeps its own
/// `abrir` for user `[encargo]`/`[bloqueo]` messages.)
pub fn asegurar_compromiso(
    base: &rusqlite::Connection,
    req: &EnsureRequest<'_>,
) -> Result<Asegurado, crate::Error> {
    asegurar(base, req, None, PLAZO_SECS, None)
}

/// Like [`asegurar_compromiso`], with the effective term the row's `vence_ts`
/// is computed from (the drain passes the configured one; producers that
/// know no configuration use the default). The term applies to the row it
/// leaves open, also when it already existed: a merge keeps the old row but
/// not an old due instant (a `Terminada` supervisor passes 0 and owes its
/// answer on this pass).
pub fn asegurar_con_plazo(
    base: &rusqlite::Connection,
    req: &EnsureRequest<'_>,
    plazo: i64,
) -> Result<Asegurado, crate::Error> {
    let asegurado = asegurar(base, req, None, plazo, None)?;
    if let Some(vence) = relay_log::compromiso::vence_de(asegurado.encargo.quieto_desde(), plazo) {
        relay_log::compromiso::fijar_vence(base, &asegurado.encargo, Some(vence))?;
    }
    Ok(asegurado)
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
    asegurar(base, req, Some(raiz), PLAZO_SECS, None)
}

/// Like [`asegurar_compromiso`], with the project's top role: its mailbox
/// outranks any other holder on the object, so an escalation to the PO keeps
/// the PO's own commitment instead of merging it into a lower rung's row.
pub fn asegurar_para_arriba(
    base: &rusqlite::Connection,
    req: &EnsureRequest<'_>,
    arriba: &str,
) -> Result<Asegurado, crate::Error> {
    asegurar(base, req, None, PLAZO_SECS, Some(arriba))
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

/// Whether `requester` takes over the object's open commitment held by
/// `holder` (COMPROMISO-UNO-POR-OBJETO). The ladder runs dev → roles and
/// only climbs: a launch hands the ticket to its dev, a live dev keeps it
/// against any non-top role until the ladder closes its row, and the
/// project's top role (`arriba`, the PO) outranks every holder, a dev
/// included — an escalation to the PO must land on the PO's mailbox even
/// when the launch already opened the ticket row for its (dead) dev. A
/// holder of the same rung keeps it: a re-ensuring producer (the board)
/// would otherwise flip it every pass.
fn toma(holder: &str, requester: &str, arriba: Option<&str>) -> bool {
    fn peldano(buzon: &str, arriba: Option<&str>) -> u8 {
        if buzon.starts_with("dev-") {
            0
        } else if Some(buzon) == arriba {
            2
        } else {
            1
        }
    }
    if holder == requester {
        return true;
    }
    // The top role outranks any other holder (see `asegurar_para_arriba`):
    // checked before the live-dev rule, which only binds non-top roles.
    if Some(requester) == arriba {
        return true;
    }
    match (peldano(holder, arriba), peldano(requester, arriba)) {
        (_, 0) => true,
        (0, _) => false,
        (h, r) => r > h,
    }
}

/// The next key to try when one is taken: `id#2`, `id#3`, …
fn siguiente_clave(candidate: &str) -> String {
    match candidate.rsplit_once('#') {
        Some((stem, n)) if n.parse::<u32>().is_ok() => {
            format!("{stem}#{}", n.parse::<u32>().unwrap_or(1) + 1)
        }
        _ => format!("{candidate}#2"),
    }
}

fn asegurar(
    base: &rusqlite::Connection,
    req: &EnsureRequest<'_>,
    root: Option<&str>,
    plazo: i64,
    arriba: Option<&str>,
) -> Result<Asegurado, crate::Error> {
    if !relay_log::compromiso::objeto_valido(req.object) {
        return Err(crate::Error::Drenaje(format!(
            "object refused (a producer never opens object-less commitments): {}",
            req.object
        )));
    }
    // COMPROMISO-UNO-POR-OBJETO: one open commitment per object, whoever
    // holds it and at whichever head: the ensure merges into it, handing it
    // over when the ladder says so, never opening a second row.
    if let Some(existing) = relay_log::compromiso::abierta_del_objeto(base, req.object)? {
        let mut existing = existing;
        let mut is_new = false;
        // The taker brings its head along; a kept row keeps its own.
        let (holder, object) = if toma(&existing.para, req.holder, arriba) {
            (req.holder.to_string(), req.object.to_string())
        } else {
            (
                existing.para.clone(),
                existing
                    .objeto
                    .clone()
                    .unwrap_or_else(|| req.object.to_string()),
            )
        };
        if holder != existing.para || existing.objeto.as_deref() != Some(object.as_str()) {
            let mut candidate = if holder == existing.para || req.message_id.is_empty() {
                existing.id.clone()
            } else {
                req.message_id.to_string()
            };
            while !relay_log::compromiso::reasignar(
                base, &existing, &holder, &candidate, req.sender, &object,
            )? {
                candidate = siguiente_clave(&candidate);
                if candidate.len() > existing.id.len().max(req.message_id.len()) + 4 {
                    return Err(crate::Error::Drenaje(format!(
                        "no free key to hand {} over to {holder}",
                        existing.id
                    )));
                }
            }
            existing =
                relay_log::compromiso::obtener(base, &holder, &candidate)?.unwrap_or(existing);
            is_new = true;
        }
        if !req.facts.vacio() {
            let mut merged = crate::siguiente::hechos_de(&existing);
            merged.merge(req.facts);
            let json =
                serde_json::to_string(&merged).map_err(|e| crate::Error::Drenaje(e.to_string()))?;
            relay_log::compromiso::fijar_hechos(base, &existing, &json)?;
            existing = relay_log::compromiso::obtener(base, &existing.para, &existing.id)?
                .unwrap_or(existing);
        }
        let existing = estampar_raiz(base, &existing, root)?;
        return Ok(Asegurado {
            encargo: existing,
            is_new,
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
            plazo,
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
        candidate = siguiente_clave(&candidate);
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
/// - an `[encargo]` to a role mailbox, from a person, or (S1) from a system
///   sender that declared the object whose event fulfils it (`con_objeto`).
///   The PO's mailbox is a role mailbox like any other for a person: a
///   person's `[encargo]` to the PO opens one with or without an object (so
///   another project's PO gets the same follow-up as any role). A system
///   sender's `[encargo]` to the PO never opens one, object or not: the PO
///   is the rung that watches the ladder, not a holder of system notices;
/// - a `[bloqueo]` from a person (a dev, a PM, the PO);
/// - a `[decisión]` from a PM to a mailbox that is not a PM (a question to the
///   PO). The PO's `[decisión]` to a PM is a directive and opens nothing.
///
/// A message to oneself (`de == para`) opens nothing. The mailboxes of the
/// roles come from `cfg`: no name decides a role.
#[must_use]
pub fn abre(
    texto: &str,
    de: &str,
    para: &str,
    con_objeto: bool,
    cfg: &relay_config::ProyectoConfig,
) -> bool {
    if de == para {
        return false;
    }
    let persona = !is_system_sender(de);
    let po = relay_config::po_de(cfg);
    let es_pm = |buzon: &str| buzon != po && relay_config::roles::es_pm(buzon, cfg);
    match etiqueta(texto).as_str() {
        "encargo" => {
            if para == po {
                persona
            } else {
                es_pm(para) && (con_objeto || persona)
            }
        }
        "bloqueo" => persona,
        "decisión" | "decision" => persona && es_pm(de) && !es_pm(para),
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

/// Owner notice when the escalation's supervisor has no process (its session
/// is proven dead): it says that instead of claiming the obligation is
/// overdue, which would blame the holder for a mailbox nobody can read.
#[must_use]
pub fn escalamiento_sin_proceso(e: &Encargo) -> String {
    format!(
        "[al-dueño] supervisor sin proceso: {} {}.",
        e.para,
        falta(e)
    )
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
