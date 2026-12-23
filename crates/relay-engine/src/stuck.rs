//! Stuck transitory receipts: one owner-wide deadline per state.
//
// Every transitory receipt (`encolado`, `lanzado`, `en_gate`) carries an
// owner-wide deadline. Past it without progress the receipt leaves limbo on
// its own (to `descartado` with reason `atascado: <state> <timeout>`) and the
// supervisor gets one notice naming it. The row keeps deriving from receipts, so
// dependents unblock with no human.
//
// The deadline lives here and nowhere else: a single constant feeds every
// caller through [`canonical`]. There are no per-caller lists of tickets
// or states.
//
// Age is only the minimum threshold. Past it, the sweep needs a fact without
// an owner: `encolado` with no queue file sustaining it, `en_gate` with no
// live row and no green verdict (a dead gate without a verdict, or a red one
// with no new row). Legitimate waits — quota, dependencies, a green gate
// awaiting register/signature — keep their receipt however old. Exception
// (DEV-MUERTO-PRONTO, DEV-INTERRUMPIDO-CAIDO): a `lanzado` whose dev is
// already dead only waits the short [`DEAD_DEV_GRACE_S`] grace, then moves
// to `Caido` by event (status [`CAIDO_STATUS`]) instead of a discard: one
// with work on disk is never discarded and the supervisor gets one `[encargo]`
// naming the rescued path, a clean tree follows the normal sweep notice.
// Exception (DEV-CAIDO-SE-REANUDA): a dead `lanzado` whose session already
// spent its one watcher resume ([`Input::sesion_ya_reanudada`]) goes to
// `Caido` at once, skipping both the grace and the recent-write/commit
// wait — but never a live delivery or live work under its worktree
// ([`Input::trabajo_vivo`]), and never inside the margin of an accepted
// resume ([`Input::corte_en_margen`]).
#![forbid(unsafe_code)]

use std::path::Path;

use serde_json::Value;

/// Seconds a transitory receipt may sit without progress (6 h).
pub const STUCK_TIMEOUT_S: f64 = 21_600.0;

/// Grace for a `lanzado` whose dev session is already dead (10 min).
///
/// The 6 h deadline makes sense for `encolado` (quota, dependencies) and
/// `en_gate`, but a dead dev is a fact already known (`session_alive`):
/// past this short grace from the start the receipt leaves limbo instead
/// of waiting hours. The grace covers a session still starting or still
/// being reported alive.
pub const DEAD_DEV_GRACE_S: f64 = 600.0;

/// Prefix of the reason a live `lanzado` past its per-attempt cap writes
/// (DEV-VIDA-INTENTO point 4), under the `atascado:` prefix
/// [`already_swept`] recognises.
pub const CAP_REASON_PREFIX: &str = "atascado: lanzado sobre el tope";

/// Reason a live `lanzado` without real progress past `cap_s` lands with.
#[must_use]
pub fn cap_reason(cap_s: f64) -> String {
    format!("{CAP_REASON_PREFIX} {}s", cap_s as u64)
}

/// Window a commit or worktree write still counts as a sign of life
/// (30 min): a dev that committed or wrote that recently is working, even
/// when its harness session already reads dead (the watcher cuts without
/// warning). Covers a full deliver cycle after the session record goes
/// stale, without pinning a truly abandoned dev forever.
pub const RECENT_ACTIVITY_S: f64 = 1_800.0;

/// Mark on a `lanzado` receipt whose dead dev left work on disk: its one
/// `[encargo]` already went out (DEV-MUERTO-PRONTO), so later
/// sweeps stay silent.
pub const MARCA_DEV_MUERTO: &str = "dev_muerto";

/// Terminal status a dead dev without delivery now lands in: the receipt
/// status the single writer derives to `Caido` (`sin_entrega`, the same
/// landing the launcher reap already writes for a failed turn).
pub const CAIDO_STATUS: &str = "sin_entrega";

pub use relay_engine_base::lanzador::reintento::TOPE_REINTENTOS_AUTO;

/// Closed-list cause of one dead launch (RELANZAR-MOTIVO): a session existed
/// but never delivered (`sin-avance`), or no session ever opened
/// (`sin-sesion`) — the same derivation `causa_derivada` applies to a
/// `Caido`, named here from the recorded facts only.
#[must_use]
pub fn causa_muerte(entry: &Value, receipt: &Value) -> &'static str {
    let sesion = |v: &Value| {
        v.get("session")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty())
    };
    if sesion(entry) || sesion(receipt) {
        relay_log::causa_derivada::Causa::SinAvance.nombre()
    } else {
        relay_log::causa_derivada::Causa::SinSesion.nombre()
    }
}

/// Prior deaths of `ticket` with `causa`, counted over the receipts the
/// event store projects: the automatic-retry counter of a chain. A death
/// counts twice over its life — landed `sin_entrega` (cause derived from
/// the recorded session) and, once a `--retry` supersedes it, as the
/// `descartado`/`superseded` receipt carrying that same cause and its
/// `superseded_by` successor — so the count survives the relaunch it
/// authorized. A plain discard (no successor) is not a spent death. The
/// death being swept is not counted yet (its receipt still reads
/// `lanzado` when this runs), and its own id never counts.
#[must_use]
pub fn muertes_previas<'a>(
    receipts: impl Iterator<Item = &'a Value>,
    ticket: &str,
    causa: &str,
    excluir: &str,
) -> u32 {
    let consumida = |r: &Value| {
        // A superseded predecessor: the retry that replaced it spent the
        // death, and the receipt kept the closed cause it was relaunched
        // with plus the successor that replaced it.
        matches!(
            r.get("status").and_then(Value::as_str),
            Some("descartado" | "discarded" | "superseded")
        ) && r.get("causa").and_then(Value::as_str) == Some(causa)
            && r.get("superseded_by")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty())
    };
    receipts
        .filter(|r| {
            r.get("ticket").and_then(Value::as_str) == Some(ticket)
                && r.get("id").and_then(Value::as_str) != Some(excluir)
                && (consumida(r)
                    || (matches!(
                        r.get("status").and_then(Value::as_str),
                        Some("sin_entrega" | "excepcion" | "caido")
                    ) && causa_muerte(&Value::Null, r) == causa))
        })
        .count() as u32
}

/// The dead attempt's own launch fields a retry inherits: its prompt, its
/// project (the `--repo`), and its harness/model when it was launched
/// with them. Empty fields are omitted from the argv (see
/// [`argv_reintento`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Relanzamiento<'a> {
    pub prompt: &'a str,
    pub project: &'a str,
    pub harness: &'a str,
    pub modelo: &'a str,
}

/// The argv of one automatic `--retry` relaunch: the same CLI a person
/// runs, with every flag `encolar` refuses to do without under launchd
/// (cwd `/`): `--repo` from the dead attempt's `project` (without it
/// `validar` rejects the enqueue), `--harness`/`--modelo` when the dead
/// attempt carried them (without `--modelo` the retry silently falls back
/// to `[roles.dev]`), and the closed `--causa`. Empty optional fields are
/// omitted, so callers that cannot launch (no prompt, no project) pass
/// nothing here at all and take the notice path instead.
#[must_use]
pub fn argv_reintento(
    inbox: &Path,
    ticket: &str,
    causa: &str,
    relanzamiento: Relanzamiento<'_>,
) -> Vec<String> {
    let mut args = vec![
        "inbox".to_string(),
        "lanzar".to_string(),
        inbox.display().to_string(),
        "--ticket".to_string(),
        ticket.to_string(),
    ];
    for (flag, valor) in [
        ("--prompt", relanzamiento.prompt),
        ("--repo", relanzamiento.project),
        ("--harness", relanzamiento.harness),
        ("--modelo", relanzamiento.modelo),
    ] {
        if !valor.is_empty() {
            args.push(flag.to_string());
            args.push(valor.to_string());
        }
    }
    args.push("--retry".to_string());
    args.push("--causa".to_string());
    args.push(causa.to_string());
    args
}

/// The one escalation notice when the automatic retries run out: names the
/// ticket, the cause and the exact relaunch command a person runs, built by
/// [`argv_reintento`] — the very argv the motor fires automatically — so the
/// command in the one message that needs human judgment is executable as
/// written (`--prompt` and `--repo` included, as the CLI demands).
#[must_use]
pub fn mensaje_escalamiento(
    ticket: &str,
    id: &str,
    causa: &str,
    inbox: &Path,
    relanzamiento: Relanzamiento<'_>,
) -> String {
    let comando = argv_reintento(inbox, ticket, causa, relanzamiento).join(" ");
    format!(
        "[stuck] {ticket}: {id} ended without delivery ({causa}) after \
         {TOPE_REINTENTOS_AUTO} automatic retries; escalated to the PO. \
         Relaunch with `relay {comando}` if still wanted."
    )
}

/// Terminal fields every Caido path writes in the same step: the receipt
/// status the single writer derives to `Caido` (`sin_entrega`) plus its
/// motive. Like [`discard_fields`], each path adds its own clock stamp on
/// top (`avisado_ts` in the motor).
#[must_use]
pub fn caido_fields(reason: &str) -> serde_json::Map<String, serde_json::Value> {
    serde_json::Map::from_iter([
        (
            "status".to_string(),
            serde_json::Value::String(CAIDO_STATUS.to_string()),
        ),
        (
            "motivo".to_string(),
            serde_json::Value::String(reason.to_string()),
        ),
    ])
}

/// Terminal status every discard path writes in the same step.
///
/// The old spelling (`descartado`); readers normalize it to `discarded`
/// through `relay_log::consultas::normalizar`, so both spellings count as
/// terminal everywhere.
pub const DISCARDED_STATUS: &str = "descartado";

/// The terminal receipt every discard path writes in the same step.
///
/// One shared function for `descartar`, `Stuck` and the one-shot migration:
/// the receipt status plus its motive. Each path adds its own clock stamp
/// on top (`fecha` in the CLI, `avisado_ts` in the motor).
#[must_use]
pub fn discard_fields(reason: &str) -> serde_json::Map<String, serde_json::Value> {
    serde_json::Map::from_iter([
        (
            "status".to_string(),
            serde_json::Value::String(DISCARDED_STATUS.to_string()),
        ),
        (
            "motivo".to_string(),
            serde_json::Value::String(reason.to_string()),
        ),
    ])
}

/// Canonical transitory name for a receipt status, or `None`.
///
/// Legacy spellings map to the same deadline: queue states stay Spanish, and
/// the canonical English catalog (`queued`, `launched`/`launching`, `in_gate`)
/// resolves to the same owner-wide timeout.
#[must_use]
pub fn canonical(state: &str) -> Option<&'static str> {
    match relay_log::consultas::normalizar(state) {
        "encolado" | "queued" => Some("encolado"),
        "lanzado" | "launched" | "launching" => Some("lanzado"),
        "en_gate" | "in_gate" => Some("en_gate"),
        _ => None,
    }
}

/// Reason written into the discarded receipt: `atascado: <state> <timeout>s`.
/// A dead `lanzado` moves to `Caido` (never discarded) with its dev-dead
/// reason: `atascado: lanzado sin dev <grace>s` (DEV-MUERTO-PRONTO),
/// still under the `atascado:` prefix [`already_swept`] recognises.
#[must_use]
pub fn reason_for(state: &str) -> Option<String> {
    canonical(state).map(|name| match name {
        "lanzado" => format!("atascado: lanzado sin dev {}s", DEAD_DEV_GRACE_S as u64),
        _ => format!("atascado: {name} {}s", STUCK_TIMEOUT_S as u64),
    })
}

/// Whether the receipt was already swept: its reason names a stuck discard.
#[must_use]
pub fn already_swept(receipt: &Value) -> bool {
    receipt
        .get("motivo")
        .and_then(Value::as_str)
        .is_some_and(|reason| reason.starts_with("atascado:"))
}

/// What the gate already judged for one pedido.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateVerdict {
    /// The gate passed: the receipt waits for register/signature, not for
    /// the gate. A green gate leaves the receipt `en_gate` until it is
    /// signed, with no live row behind it.
    Green,
    /// The gate failed it (`rojo`, `error`): a dead end with no new row.
    Red,
}

/// Pure input of one stuck decision.
pub struct Input<'a> {
    /// The receipt's raw `status`.
    pub state: &'a str,
    /// Whether the dev session still runs (only gates `lanzado`).
    pub session_alive: bool,
    /// Whether the request's worktree holds work on disk — commits past
    /// its base neither pushed nor integrated, or uncommitted changes.
    /// It no longer keeps a dead `lanzado`: such a receipt still moves to
    /// `Caido`, only the notice differs (`[encargo]` naming the rescued
    /// path instead of the plain `Caido` notice).
    pub work_on_disk: bool,
    /// Whether a queue file still sustains the pedido (only gates
    /// `encolado`): `.json`, `.json.claim` or `.json.blocked`. Waiting for
    /// quota or a dependency is legitimate, however old.
    pub queue_held: bool,
    /// Whether a live `entrega` of the request waits in the gate queue
    /// (gates `en_gate` and `lanzado`: a running gate still owns the
    /// verdict, also after the dev that queued it ended).
    pub gate_live: bool,
    /// The gate's latest verdict for the pedido (gates `en_gate` and
    /// `lanzado` with no live row; for a `lanzado` the caller only counts
    /// rows queued since the attempt in course started, see
    /// [`gate_verdict_desde`]): a green verdict still owns the receipt, a red one or
    /// no verdict at all (the gate died mid-run, case 72913) lets it go.
    pub gate_verdict: Option<GateVerdict>,
    /// Start of the stuck clock (launch, delivery or resume mark); `None`
    /// never expires (fail closed).
    pub started: Option<f64>,
    /// Recent signs of life beyond the harness session (only gates
    /// `lanzado`): a fresh commit on the request's branch, a live
    /// `entregar` process for the pedido, or recent worktree activity. A
    /// dev showing these is working with a stale session record, never a
    /// dead dev: the sweep keeps its receipt however old.
    pub recent_activity: bool,
    /// Whether this session already spent its one cut resume in the
    /// watcher (DEV-CAIDO-SE-REANUDA: the `.reanudados` mark), the resume
    /// refused or the resumed session ended again past the accepted
    /// margin. Only gates a dead `lanzado`: such a session goes `Caido`
    /// at once, with no grace and no recent-write/commit wait, because
    /// its one resume is spent — but only with no live work (see
    /// [`Input::trabajo_vivo`]).
    pub sesion_ya_reanudada: bool,
    /// Whether the cut resume was accepted and this sweep still falls
    /// inside the short margin since it (the queued-message-before-busy
    /// gap): the session may not read alive yet without being a second
    /// cut, so a dead `lanzado` keeps its receipt until the margin
    /// passes. Only gates `lanzado`.
    pub corte_en_margen: bool,
    /// Live work of the dev beyond the harness session (only gates a
    /// spent cut resume of a dead `lanzado`): a real `entregar` of the
    /// pedido in flight, or a live process of the dev's own turn under
    /// its worktree. Such a dev is mid-delivery or mid-work, never a
    /// fallen one: the receipt stays however spent the cut mark is.
    /// Recent writes or a recent commit alone are not this.
    pub trabajo_vivo: bool,
    /// Hard cap of one attempt (`[topes] intento_tope_s`, only gates a live
    /// `lanzado`): past it without recent signs of life the attempt fails
    /// instead of holding its slot forever (DEV-VIDA-INTENTO point 4).
    pub attempt_cap_s: f64,
    /// Now, in epoch seconds.
    pub now: f64,
}

/// The discard-or-Caido reason, or `None` when the receipt stays.
///
/// Age is only the minimum threshold: past it, only a fact without an owner
/// leaves limbo. Recent signs of life on a `lanzado`, a queue file
/// (`encolado`), a live gate row or a green verdict (`en_gate`) owns the
/// receipt; a dead end past the deadline does not. A live dev owns its
/// `lanzado` only up to the per-attempt cap ([`Input::attempt_cap_s`]).
/// A dead `lanzado` past the grace, or a live one past the cap, leaves to
/// `Caido`, with or without work on disk (the work only changes the
/// notice to an `[encargo]`).
#[must_use]
pub fn decide(input: &Input, receipt: &Value) -> Option<String> {
    let name = canonical(input.state)?;
    if already_swept(receipt) {
        return None;
    }
    let started = input.started?;
    if input.now <= started {
        return None;
    }
    // A `lanzado` with a dead session only gets the short grace
    // (DEV-MUERTO-PRONTO); a live one its per-attempt cap
    // (DEV-VIDA-INTENTO); every other case keeps the owner-wide 6 h.
    let entregado_a_cola = input.gate_live || input.gate_verdict == Some(GateVerdict::Green);
    // ROJO-NO-ES-CAIDO: a `lanzado` whose delivery the gate judged red is
    // a delivered dev awaiting rework, not a dead one. The red verdict
    // already opened its obligation; `Caido` ("lanzado sin dev")
    // would only misname it and send a second, wrong notice.
    if name == "lanzado" && (entregado_a_cola || input.gate_verdict == Some(GateVerdict::Red)) {
        return None;
    }
    // DEV-CAIDO-SE-REANUDA: a `lanzado` whose session already spent its
    // one watcher resume (refused, or resumed and ended again without
    // delivering) is a fallen dev now, in this same pass: neither the
    // dead-dev grace nor recent worktree writes or a recent commit —
    // the cut itself wrote those — keep it. The existing `Caido` path
    // and its automatic retry take it from here. Two keeps stand before
    // it: an accepted resume still inside its margin (the message is
    // queued, the session not busy yet — an idle read there is not a
    // second cut), and live work of the dev (a delivery in flight or a
    // live process under its worktree), which a resumed session running
    // in the shared service legitimately shows while `viveza_de` reads
    // it dead. A resumed session that is alive again is not this case:
    // it falls to the live branch below.
    if name == "lanzado" && !input.session_alive && input.corte_en_margen {
        return None;
    }
    if name == "lanzado" && input.sesion_ya_reanudada && !input.session_alive {
        return if input.trabajo_vivo {
            None
        } else {
            reason_for(name)
        };
    }
    // VIGIA-SIN-FALSO-CAIDO: a `lanzado` showing recent signs of life is a
    // dev with a stale harness session, not a dead one. The watcher's cut
    // lands while the dev commits or runs `entregar`; the receipt stays.
    if name == "lanzado" && input.recent_activity {
        return None;
    }
    let sin_dev = name == "lanzado" && !input.session_alive;
    // DEV-VIDA-INTENTO point 4: a live `lanzado` is no longer kept forever;
    // past the per-attempt cap without signs of life it fails like a dead
    // one, so its slot frees and the supervisor hears it.
    if name == "lanzado" && input.session_alive {
        return (input.now - started > input.attempt_cap_s)
            .then(|| cap_reason(input.attempt_cap_s));
    }
    let deadline = if sin_dev {
        DEAD_DEV_GRACE_S
    } else {
        STUCK_TIMEOUT_S
    };
    if input.now - started <= deadline {
        return None;
    }
    match name {
        "encolado" if input.queue_held => None,
        "en_gate" if entregado_a_cola => None,
        _ => reason_for(name),
    }
}

/// Whether a queue stage still sustains `id` in the launch queue of `inbox`:
/// `.json`, `.json.claim` or `.json.blocked`, judged in `relay-log`
/// (`queue_sustains`: the row suffix — the `estado_fila` row's stage — or a
/// live queue file behind it; existence, not parseability, decides there).
/// A discarded stage sustains nothing.
#[must_use]
pub fn queue_held(inbox: &Path, id: &str) -> bool {
    let base = relay_engine_base::receipt_base::base(inbox);
    relay_log::queue_sustains(base.as_ref(), inbox, id)
}

/// The gate's latest verdict for `id` over `entrega` rows (the queue
/// projection): the row's own record wins over the row state, and the newest
/// row (highest `seq`) wins over older ones. `ok` maps to green,
/// `rojo`/`error` to red; `interrumpido` without a record (the gate died
/// without judging, case 72913), `espera`, `reemplazado` rows, merges and
/// unknown strings map to no verdict. Live rows carry no verdict: the caller
/// keeps those through `gate_live`.
#[must_use]
pub fn gate_verdict(rows: &[relay_gate::cola::Entrada], id: &str) -> Option<GateVerdict> {
    gate_verdict_desde(rows, id, None)
}

/// Like [`gate_verdict`], but only a verdict queued since `desde` counts:
/// a correction reuses the same pedido id, so the previous attempt's gate
/// row must not keep (or condemn) the attempt in course
/// (DEV-CAIDO-EN-CORRECCION). With `desde` known, a newest row enqueued
/// before it judges nothing; a row without a known enqueue time still
/// counts, so an unknown stamp conserves the pedido. `None` counts every
/// row, as [`gate_verdict`] always did.
#[must_use]
pub fn gate_verdict_desde(
    rows: &[relay_gate::cola::Entrada],
    id: &str,
    desde: Option<f64>,
) -> Option<GateVerdict> {
    let mut latest: Option<&relay_gate::cola::Entrada> = None;
    for row in rows.iter().filter(|row| {
        row.tipo == "entrega"
            && row.estado != relay_gate::cola::REEMPLAZADO
            && (row.resto.get("request_id").and_then(Value::as_str) == Some(id)
                || row
                    .resto
                    .get("origen")
                    .and_then(|origen| origen.get("request_id"))
                    .and_then(Value::as_str)
                    == Some(id))
    }) {
        if latest.is_none_or(|best: &relay_gate::cola::Entrada| row.seq >= best.seq) {
            latest = Some(row);
        }
    }
    let row = latest?;
    if let Some(desde) = desde {
        let encolado = row.encolado_ts;
        if encolado.is_finite() && encolado > 0.0 && encolado < desde {
            return None;
        }
    }
    for estado in row
        .veredicto
        .as_ref()
        .map(|record| record.estado.as_str())
        .into_iter()
        .chain(std::iter::once(row.estado.as_str()))
    {
        match estado {
            "ok" => return Some(GateVerdict::Green),
            "rojo" | "error" => return Some(GateVerdict::Red),
            _ => {}
        }
    }
    None
}

/// Start of the stuck clock: the launch record, then the receipt stamps
/// (same priority as the stopped-dev clock).
#[must_use]
pub fn started_of(entry: &Value, receipt: &Value) -> Option<f64> {
    crate::reglas::epoch(entry.get("ts"))
        .or_else(|| crate::reglas::epoch(receipt.get("created")))
        .or_else(|| crate::reglas::epoch(receipt.get("ts")))
        .or_else(|| crate::reglas::epoch(receipt.get("fecha")))
        .or_else(|| crate::reglas::epoch(entry.get("created")))
}

/// One notice for a swept receipt: names the receipt, its state and
/// its reason.
#[must_use]
pub fn notice(ticket: &str, id: &str, state: &str, reason: &str, inbox: &Path) -> String {
    let plazo = if state == "lanzado" {
        DEAD_DEV_GRACE_S
    } else {
        STUCK_TIMEOUT_S
    };
    format!(
        "[stuck] {ticket}: {id} stuck in {state} past {}s with no progress; discarded ({reason}). \
         Relaunch with `relay inbox lanzar {} --ticket {ticket} --retry` if still wanted.",
        plazo as u64,
        inbox.display(),
    )
}

/// One `[encargo]` for a `lanzado` whose dev died with work on
/// disk (DEV-MUERTO-PRONTO, DEV-INTERRUMPIDO-CAIDO): names the ticket, the
/// pedido and the rescued path (directory and branch) so relaunching is one
/// command. The receipt already moved to `Caido` by event; the mark
/// ([`MARCA_DEV_MUERTO`]) keeps later sweeps silent.
#[must_use]
pub fn dead_dev_notice(
    ticket: &str,
    id: &str,
    directory: &str,
    branch: &str,
    inbox: &Path,
) -> String {
    let rescued = if directory.is_empty() {
        "unrecorded path".to_string()
    } else if branch.is_empty() {
        directory.to_string()
    } else {
        format!("{directory} (branch {branch})")
    };
    format!(
        "[encargo] {ticket}: {id} ended without delivery with work on disk \
         (commits past the base or uncommitted changes): the work stays in \
         {rescued}; relaunch with `relay inbox lanzar {} --ticket {ticket} --retry`; \
         nothing was swept so that work is not lost.",
        inbox.display(),
    )
}

/// One notice for a `lanzado` whose dead dev left a clean tree:
/// the pedido is now `Caido` (status `sin_entrega`), and the usual sweep
/// cleanup applies to its worktree. Like [`notice`], one per receipt (the
/// `atascado:` reason keeps later sweeps silent through
/// [`already_swept`]).
#[must_use]
pub fn caido_notice(ticket: &str, id: &str, reason: &str, inbox: &Path) -> String {
    let hecho = if reason.starts_with(CAP_REASON_PREFIX) {
        "ran past the per-attempt cap without progress; its dev is stopped and its slot freed"
    } else {
        "ended without delivery with a dead dev"
    };
    format!(
        "[stuck] {ticket}: {id} {hecho}; \
         now Caido ({reason}). Relaunch with \
         `relay inbox lanzar {} --ticket {ticket} --retry` \
         if still wanted.",
        inbox.display(),
    )
}

#[cfg(test)]
mod pruebas {
    use serde_json::json;

    use super::*;

    #[test]
    fn la_causa_de_muerte_separa_sesion_de_sin_sesion() {
        let sin = Value::Null;
        assert_eq!(
            causa_muerte(&sin, &json!({"session": "ses-1"})),
            "sin-avance"
        );
        assert_eq!(
            causa_muerte(&json!({"session": "ses-2"}), &json!({})),
            "sin-avance"
        );
        assert_eq!(causa_muerte(&sin, &json!({})), "sin-sesion");
        assert_eq!(causa_muerte(&sin, &json!({"session": ""})), "sin-sesion");
    }

    #[test]
    fn las_muertes_previas_cuentan_solo_la_misma_causa_del_ticket() {
        let recibos = [
            json!({"id": "a", "ticket": "T", "status": "sin_entrega", "session": "s"}),
            json!({"id": "b", "ticket": "T", "status": "sin_entrega", "session": "s"}),
            json!({"id": "c", "ticket": "T", "status": "sin_entrega"}),
            json!({"id": "d", "ticket": "OTRO", "status": "sin_entrega", "session": "s"}),
            json!({"id": "e", "ticket": "T", "status": "lanzado", "session": "s"}),
            // Superseded by the retry it authorized: still a spent death.
            json!({"id": "f", "ticket": "T", "status": "descartado", "causa": "sin-avance", "superseded_by": "g"}),
            // A plain discard without successor is not a spent death.
            json!({"id": "h", "ticket": "T", "status": "descartado", "causa": "sin-avance"}),
        ];
        assert_eq!(muertes_previas(recibos.iter(), "T", "sin-avance", "z"), 3);
        assert_eq!(muertes_previas(recibos.iter(), "T", "sin-sesion", "z"), 1);
        assert_eq!(muertes_previas(recibos.iter(), "T", "sin-avance", "a"), 2);
    }

    #[test]
    fn el_mensaje_de_escalamiento_nombra_el_comando_con_la_causa() {
        let relanzamiento = Relanzamiento {
            prompt: "/g/prompts/T-1.md",
            project: "/repo",
            harness: "harness-x",
            modelo: "modelo-x",
        };
        let texto = mensaje_escalamiento(
            "T-1",
            "P-1",
            "sin-avance",
            Path::new("/g/inbox"),
            relanzamiento,
        );
        assert!(
            texto.contains(
                "relay inbox lanzar /g/inbox --ticket T-1 --prompt /g/prompts/T-1.md \
                 --repo /repo --harness harness-x --modelo modelo-x \
                 --retry --causa sin-avance"
            ),
            "{texto}"
        );
        assert!(texto.contains("escalated to the PO"), "{texto}");
        // The named command is the automatic argv itself, flag for flag.
        let argv = argv_reintento(Path::new("/g/inbox"), "T-1", "sin-avance", relanzamiento);
        assert!(
            texto.contains(&format!("relay {}", argv.join(" "))),
            "{texto}"
        );
    }

    /// CAUSA-DERIVADA: los avisos no dictan la causa del PM; el motor la
    /// deriva del hecho registrado.
    #[test]
    fn los_avisos_no_dictan_la_causa_del_pm() {
        let en = Path::new("/g/inbox");
        for texto in [
            notice("T", "P", "lanzado", "atascado: lanzado 600s", en),
            caido_notice("T", "P", "atascado: lanzado 600s", en),
            dead_dev_notice("T", "P", "/w", "dev/P", en),
        ] {
            assert!(!texto.contains("--causa"), "{texto}");
        }
    }
}
