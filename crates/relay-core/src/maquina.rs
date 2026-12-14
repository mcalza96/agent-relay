//! Contract table of the order state machine.
//!
//! This module describes the machine; it never moves it. Transitions happen
//! only in `transicion::aplicar` (re-exported here). `is_allowed` is derived
//! from `aplicar`, never a second table: it runs the event against a minimal
//! probe order built in the queried state and reports whether `aplicar`
//! accepts it. A new state or event keeps compiling here by construction;
//! `state_name`/`event_name` stay exhaustive so they still break the build
//! until the new case is covered, the same pattern `transicion.rs` uses.
//!
//! Single writer: `relay-log` is the only crate that opens `eventos.db`
//! read-write (SQLite WAL). The motor writes through it (`registrar`,
//! `registrar_recibo`); every other crate reads through `consultas` or the
//! projections. The `single_writer` architecture test pins this: any raw
//! read-write open of the event store outside `relay-log` fails the build.

use crate::estado::{Estado, Intento, Pedido};
use crate::evento::{Actor, Evento, Instante};
use crate::ids::{ArbolId, IntentoId, NumeroPr, PedidoId, SesionId, Sha, Ticket};

pub use crate::transicion::{aplicar, Rechazo, Transicion};

/// The only crate allowed to open the event store read-write.
pub const SINGLE_WRITER_CRATE: &str = "relay-log";

/// File name of the event store under `<inbox>/.relay`.
/// Mirrors `relay-log`'s store name; `relay-core` cannot depend on `relay-log`
/// (that would be a cycle), so the value lives here as contract.
pub const EVENT_STORE_FILE: &str = "eventos.db";

/// Which crate may open `file_name` read-write: the single writer for the
/// event store, nothing for any other file.
#[must_use]
pub fn writer_for(file_name: &str) -> Option<&'static str> {
    if file_name == EVENT_STORE_FILE {
        Some(SINGLE_WRITER_CRATE)
    } else {
        None
    }
}

/// Short stable name of a state. Exhaustive: a new state breaks the build.
#[must_use]
pub fn state_name(state: &Estado) -> &'static str {
    match state {
        Estado::Alta => "Alta",
        Estado::Encolado => "Encolado",
        Estado::Trabajando => "Trabajando",
        Estado::Entregado => "Entregado",
        Estado::EnRevision => "EnRevision",
        Estado::PrAbierta { .. } => "PrAbierta",
        Estado::Firmada { .. } => "Firmada",
        Estado::EnColaMerge => "EnColaMerge",
        Estado::Mergeado => "Mergeado",
        Estado::Cerrado => "Cerrado",
        Estado::Detenido => "Detenido",
        Estado::Caido => "Caido",
        Estado::Devuelto => "Devuelto",
        Estado::Descartado => "Descartado",
    }
}

/// Short stable name of an event. Exhaustive: a new event breaks the build.
#[must_use]
pub fn event_name(event: &Evento) -> &'static str {
    match event {
        Evento::Lanzado { .. } => "Lanzado",
        Evento::Arrancado { .. } => "Arrancado",
        Evento::Entregado { .. } => "Entregado",
        Evento::ARevision { .. } => "ARevision",
        Evento::PrAbierta { .. } => "PrAbierta",
        Evento::Firmada { .. } => "Firmada",
        Evento::EncoladaMerge { .. } => "EncoladaMerge",
        Evento::Mergeada { .. } => "Mergeada",
        Evento::Cerrado { .. } => "Cerrado",
        Evento::Detenido { .. } => "Detenido",
        Evento::Caido { .. } => "Caido",
        Evento::Devuelto { .. } => "Devuelto",
        Evento::Descartado { .. } => "Descartado",
        Evento::Reintentado { .. } => "Reintentado",
        Evento::CierreHistorico { .. } => "CierreHistorico",
        Evento::GateTerminado { .. } => "GateTerminado",
    }
}

/// Whether `(state, event)` may happen, derived from `aplicar`: it holds
/// exactly when `aplicar` accepts the event on a probe order built in
/// `state` (see `probe_for`). Descriptive only: it returns a bool and never
/// builds a `Transicion` for the caller.
#[must_use]
pub fn is_allowed(state: &Estado, event: &Evento) -> bool {
    probe_for(state, event).is_some_and(|probe| aplicar(&probe, event).is_ok())
}

/// Minimal probe order in `state` for the queried event: same order id as
/// the event (anything else fails with `PedidoDistinto` before the table is
/// even consulted), the queried state verbatim, and filler for everything
/// the table does not judge. The filler is permissive on purpose so that
/// state validity decides the outcome:
/// - `rama` comes from a `Lanzado` event, so launching is judged by state;
/// - the state's own PR number is kept when it carries one, a `Firmada`
///   event over a PR-less state gets a stand-in (a signature needs a
///   registered PR), and a `PrAbierta` event over a PR-less probe registers
///   freely;
/// - events that need a known attempt (`Arrancado`, `Entregado`, `Caido`)
///   find it announced without a session; events that need a fresh attempt
///   (`Lanzado`, `Reintentado`) find an empty log.
///
/// Head mismatches still reject: a `Firmada` for another `head` fails on a
/// real order too, so the probe reports it.
fn probe_for(state: &Estado, event: &Evento) -> Option<Pedido> {
    let ticket = Ticket::nuevo("pedido-sonda").ok()?;
    let base = Sha::nuevo("ab12cd34").ok()?;
    let pr_fallback = NumeroPr::nuevo(7).ok()?;
    let rama = match event {
        Evento::Lanzado { rama, .. } => rama.clone(),
        _ => "dev/sonda".to_string(),
    };
    let mut probe = Pedido::nuevo(event.pedido().clone(), ticket, rama);
    let pr = match state {
        Estado::PrAbierta { pr: Some(n), .. } => Some(*n),
        _ => None,
    };
    let pr = match event {
        Evento::Firmada { .. } if pr.is_none() => Some(pr_fallback),
        _ => pr,
    };
    if let Some(n) = pr {
        probe.registrar_pr(n);
    }
    match event {
        Evento::Arrancado { intento, .. }
        | Evento::Entregado { intento, .. }
        | Evento::Caido { intento, .. } => {
            probe.agregar_intento(Intento::nuevo(intento.clone(), base, None));
        }
        _ => {}
    }
    probe.fijar_estado(state.clone());
    Some(probe)
}

/// Relative path of the generated contract document from the workspace root.
/// `relay maquina` writes it; the gate regenerates and compares byte for byte.
pub const DOC_PATH: &str = "docs/MAQUINA.md";

/// Every state of the contract, in table order.
fn catalog_states() -> Option<Vec<Estado>> {
    let pr = NumeroPr::nuevo(7).ok()?;
    let head = Sha::nuevo("ab12cd34").ok()?;
    Some(vec![
        Estado::Alta,
        Estado::Encolado,
        Estado::Trabajando,
        Estado::Entregado,
        Estado::EnRevision,
        Estado::PrAbierta {
            pr: Some(pr),
            head: Some(head.clone()),
        },
        Estado::Firmada { head: Some(head) },
        Estado::EnColaMerge,
        Estado::Mergeado,
        Estado::Cerrado,
        Estado::Detenido,
        Estado::Caido,
        Estado::Devuelto,
        Estado::Descartado,
    ])
}

/// Every event of the contract, in table order, over one gate verdict.
/// Only `GateTerminado` reads `verde`; every other event ignores it.
fn catalog_events(verde: bool) -> Option<Vec<Evento>> {
    let pedido = PedidoId::nuevo("P-A").ok()?;
    let intento = IntentoId::nuevo("I-1").ok()?;
    let actor = Actor::nuevo("doc").ok()?;
    let en = Instante::nuevo("2026-12-02T12:00:00Z").ok()?;
    let head = Sha::nuevo("ab12cd34").ok()?;
    let arbol = ArbolId::nuevo("beef0102").ok()?;
    let pr = NumeroPr::nuevo(7).ok()?;
    let sesion = SesionId::nuevo("ses_1").ok()?;
    Some(vec![
        Evento::Lanzado {
            pedido: pedido.clone(),
            intento: intento.clone(),
            base: head.clone(),
            rama: "dev/a".to_string(),
            actor: actor.clone(),
            en: en.clone(),
        },
        Evento::Arrancado {
            pedido: pedido.clone(),
            intento: intento.clone(),
            sesion: sesion.clone(),
            actor: actor.clone(),
            en: en.clone(),
        },
        Evento::Entregado {
            pedido: pedido.clone(),
            intento: intento.clone(),
            head: head.clone(),
            actor: actor.clone(),
            en: en.clone(),
        },
        Evento::ARevision {
            pedido: pedido.clone(),
            arbol: arbol.clone(),
            actor: actor.clone(),
            en: en.clone(),
        },
        Evento::PrAbierta {
            pedido: pedido.clone(),
            pr,
            head: head.clone(),
            actor: actor.clone(),
            en: en.clone(),
        },
        Evento::Firmada {
            pedido: pedido.clone(),
            head: head.clone(),
            actor: actor.clone(),
            en: en.clone(),
            harness: None,
            sesion: None,
            nota: None,
        },
        Evento::EncoladaMerge {
            pedido: pedido.clone(),
            actor: actor.clone(),
            en: en.clone(),
        },
        Evento::Mergeada {
            pedido: pedido.clone(),
            actor: actor.clone(),
            en: en.clone(),
        },
        Evento::Cerrado {
            pedido: pedido.clone(),
            actor: actor.clone(),
            en: en.clone(),
        },
        Evento::Detenido {
            pedido: pedido.clone(),
            motivo: "alto".to_string(),
            actor: actor.clone(),
            en: en.clone(),
        },
        Evento::Caido {
            pedido: pedido.clone(),
            intento: intento.clone(),
            motivo: "boom".to_string(),
            actor: actor.clone(),
            en: en.clone(),
        },
        Evento::Devuelto {
            pedido: pedido.clone(),
            motivo: "revisa".to_string(),
            actor: actor.clone(),
            en: en.clone(),
        },
        Evento::Descartado {
            pedido: pedido.clone(),
            motivo: "fuera".to_string(),
            actor: actor.clone(),
            en: en.clone(),
        },
        Evento::Reintentado {
            pedido: pedido.clone(),
            intento: intento.clone(),
            base: head.clone(),
            actor: actor.clone(),
            en: en.clone(),
        },
        Evento::CierreHistorico {
            pedido: pedido.clone(),
            estado: Estado::Devuelto,
            motivo: "cierre".to_string(),
            actor: actor.clone(),
            en: en.clone(),
        },
        Evento::GateTerminado {
            pedido,
            head,
            verde,
            actor,
            en,
        },
    ])
}

/// Canonical machine section for dev prompts: states, writer rule, table home.
/// Derived from the catalog, so a new state shows up here on its own.
pub fn prompt_section() -> Option<String> {
    let states = catalog_states()?;
    let names: Vec<&str> = states.iter().map(state_name).collect();
    Some(format!(
        "Machine contract: {} states ({}). Single writer: only `{}` opens `{}` \
         read-write; the motor writes through it, everything else reads. Table: \
         `crates/relay-core/src/maquina.rs` (`is_allowed`, derived from \
         `transicion::aplicar`); contract: `{}` (generated by `relay maquina`).",
        names.len(),
        names.join(", "),
        SINGLE_WRITER_CRATE,
        EVENT_STORE_FILE,
        DOC_PATH,
    ))
}

/// How `is_allowed` answers one state over one event list.
fn allowed_row(state: &Estado, events: &[Evento]) -> Vec<bool> {
    events.iter().map(|e| is_allowed(state, e)).collect()
}

/// Full text of `docs/MAQUINA.md`, derived from `is_allowed` over the catalog.
/// Deterministic: fixed order, no timestamps. `None` only when the fixed
/// fixtures above fail to build, which the contract tests pin as impossible.
pub fn render_doc() -> Option<String> {
    let states = catalog_states()?;
    let green = catalog_events(true)?;
    let red = catalog_events(false)?;
    let mut doc = String::from(
        "# MAQUINA - order state-machine contract\n\
         \n\
         One place says which transitions exist and who may write `eventos.db`: \
         the motor. Everything else reads. Source of truth: \
         `crates/relay-core/src/maquina.rs` (`is_allowed`, derived from \
         `transicion::aplicar`; there is no second table). Generated by \
         `relay maquina`. Do not edit by hand: the gate regenerates and compares.\n\
         \n\
         ## Single writer\n\
         \n",
    );
    doc.push_str(&format!(
        "`{}` is the only crate that opens `{}` read-write (SQLite WAL). \
         The motor writes through it (`registrar`, `registrar_recibo`); every \
         other crate reads through `consultas` or the projections.\n",
        SINGLE_WRITER_CRATE, EVENT_STORE_FILE,
    ));
    doc.push_str(&format!("\n## States ({})\n\n", states.len()));
    for state in &states {
        doc.push_str(&format!("- {}\n", state_name(state)));
    }
    doc.push_str(&format!("\n## Events ({})\n\n", green.len()));
    for event in &green {
        doc.push_str(&format!("- {}\n", event_name(event)));
    }
    doc.push_str(
        "\n## Allowed transitions (green gate)\n\
         \n\
         `x` means the motor accepts the event in that state; `-` means it rejects it.\n\
         \n",
    );
    doc.push_str("| state |");
    for event in &green {
        doc.push_str(&format!(" {} |", event_name(event)));
    }
    doc.push('\n');
    doc.push_str("| --- |");
    for _ in &green {
        doc.push_str(" --- |");
    }
    doc.push('\n');
    for state in &states {
        doc.push_str(&format!("| {} |", state_name(state)));
        for allowed in allowed_row(state, &green) {
            doc.push_str(if allowed { " x |" } else { " - |" });
        }
        doc.push('\n');
    }
    doc.push_str("\n## Red gate\n\n");
    let mut diffs = Vec::new();
    for state in &states {
        let ok_green = allowed_row(state, &green);
        let ok_red = allowed_row(state, &red);
        for (i, event) in green.iter().enumerate() {
            if ok_green[i] != ok_red[i] {
                diffs.push(format!(
                    "- `{}` in `{}` is {} (green: {}).",
                    event_name(event),
                    state_name(state),
                    if ok_red[i] { "allowed" } else { "rejected" },
                    if ok_green[i] { "allowed" } else { "rejected" },
                ));
            }
        }
    }
    if diffs.is_empty() {
        doc.push_str("Same table: the red verdict changes nothing.\n");
    } else {
        doc.push_str("Same table, except:\n\n");
        for diff in diffs {
            doc.push_str(&diff);
            doc.push('\n');
        }
    }
    Some(doc)
}

/// Heading a delivery report must carry to name the transitions it touches.
pub const TRANSITIONS_SECTION: &str = "Transiciones";

/// One `State -> Event` transition named by a report mapping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NamedTransition {
    /// Name from [`state_name`].
    pub state: &'static str,
    /// Name from [`event_name`].
    pub event: &'static str,
}

/// Why a report's `## Transiciones` section does not hold.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TransitionsError {
    /// No `## Transiciones` heading in the report.
    #[error("report has no `## Transiciones` section")]
    MissingSection,
    /// The section is present but names no change→transition mapping.
    #[error("report section `## Transiciones` names no change-to-transition mapping")]
    EmptySection,
    /// A mapping line does not name a `<State> -> <Event>` transition.
    #[error("mapping `{0}` does not name a `<State> -> <Event>` transition")]
    MalformedMapping(String),
    /// A named state or event is not in the machine catalog.
    #[error("transition `{0}` is not in the machine catalog (docs/MAQUINA.md)")]
    UnknownTransition(String),
    /// Both names exist, but the machine rejects the event in that state.
    #[error("transition `{state} -> {event}` is not allowed by the machine")]
    NotAllowedTransition {
        /// State name as written in the report.
        state: String,
        /// Event name as written in the report.
        event: String,
    },
}

impl TransitionsError {
    /// The one Spanish refusal rendering of this verdict, shared by
    /// `registrar-pr` validation and the gate queue so the refusal text
    /// exists exactly once. `shown` names the report path when the caller
    /// has one (`None` in the validation layer, which never sees the path);
    /// callers add only their own prefix (`registrar-pr no registra…`,
    /// `gate: …`) around it.
    #[must_use]
    pub fn render_refusal_es(&self, shown: Option<&str>) -> String {
        let formato = "escribe al menos un mapeo `- <cambio> -> <Estado> -> <Evento>` \
                       con transiciones de `docs/MAQUINA.md`";
        let del_reporte = shown.map_or_else(String::new, |s| format!(" del reporte {s}"));
        let sujeto = shown.map_or_else(String::new, |s| format!(" {s}"));
        match self {
            TransitionsError::MissingSection => {
                format!("el reporte{sujeto} no trae la sección `## Transiciones`: {formato}")
            }
            TransitionsError::EmptySection => format!(
                "la sección `## Transiciones`{del_reporte} no trae ningún mapeo \
                 cambio→transición: {formato}"
            ),
            TransitionsError::MalformedMapping(linea) => format!(
                "el mapeo «{linea}» de `## Transiciones`{del_reporte} no se entiende: {formato}"
            ),
            TransitionsError::UnknownTransition(nombre) => format!(
                "la sección `## Transiciones`{del_reporte} nombra «{nombre}», que no \
                 está en el catálogo de la máquina (`docs/MAQUINA.md`)"
            ),
            TransitionsError::NotAllowedTransition { state, event } => format!(
                "la sección `## Transiciones`{del_reporte} nombra la transición \
                 {state} -> {event}, que la máquina no permite (`docs/MAQUINA.md`)"
            ),
        }
    }
}

/// The first `->` or `→` in `text`, as the two sides around it.
fn split_first_arrow(text: &str) -> Option<(&str, &str)> {
    let ascii = text.find("->").map(|i| (i, 2));
    let unicode = text.find('→').map(|i| (i, '→'.len_utf8()));
    let (index, width) = match (ascii, unicode) {
        (Some(a), Some(u)) if u.0 < a.0 => u,
        (Some(a), _) => a,
        (None, Some(u)) => u,
        (None, None) => return None,
    };
    Some((&text[..index], &text[index + width..]))
}

/// The first whitespace-delimited token, stripped of quotes and punctuation.
fn first_token(text: &str) -> Option<String> {
    let raw = text.split_whitespace().next()?;
    let token = raw.trim_matches(|c: char| "`'\".,;:()[]{}*".contains(c));
    (!token.is_empty()).then(|| token.to_string())
}

/// The change side of a mapping, without its bullet marker.
fn mapping_change(text: &str) -> &str {
    let trimmed = text.trim();
    let trimmed = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .unwrap_or(trimmed);
    trimmed.trim()
}

/// Whether a trimmed line ends the transitions section: a `#` or `##` heading.
fn ends_section(line: &str) -> bool {
    line == "##"
        || line
            .strip_prefix("##")
            .is_some_and(|rest| rest.starts_with(char::is_whitespace))
        || line
            .strip_prefix('#')
            .is_some_and(|rest| rest.starts_with(char::is_whitespace))
}

/// Resolve one named pair against the catalog: both names must exist and
/// [`is_allowed`] must accept the event in the state (green or red gate).
fn catalog_transition(
    state_token: &str,
    event_token: &str,
    line: &str,
) -> Result<NamedTransition, TransitionsError> {
    let states =
        catalog_states().ok_or_else(|| TransitionsError::MalformedMapping(line.to_string()))?;
    let Some(state) = states.iter().find(|state| state_name(state) == state_token) else {
        return Err(TransitionsError::UnknownTransition(state_token.to_string()));
    };
    let named_state = state_name(state);
    let mut named: Option<NamedTransition> = None;
    for verde in [true, false] {
        let events = catalog_events(verde)
            .ok_or_else(|| TransitionsError::MalformedMapping(line.to_string()))?;
        let Some(event) = events.iter().find(|event| event_name(event) == event_token) else {
            continue;
        };
        named = Some(NamedTransition {
            state: named_state,
            event: event_name(event),
        });
        if is_allowed(state, event) {
            return Ok(NamedTransition {
                state: named_state,
                event: event_name(event),
            });
        }
    }
    match named {
        Some(_) => Err(TransitionsError::NotAllowedTransition {
            state: state_token.to_string(),
            event: event_token.to_string(),
        }),
        None => Err(TransitionsError::UnknownTransition(event_token.to_string())),
    }
}

/// Extract and validate the `## Transiciones` section of a delivery report.
///
/// One shared pure check: `registrar-pr` and the gate both call this, so the
/// section contract lives in exactly one place. A mapping line names a
/// change and the transition it touches, in any of these shapes:
///
/// ```text
/// - registrar-pr refuses a report without the section -> EnRevision -> PrAbierta
/// - gate rejects a merge row -> `Firmada -> EncoladaMerge`
/// ```
///
/// The section runs from its `## Transiciones` heading to the next `#`/`##`
/// heading. Lines without an arrow are prose and are ignored. Every named
/// transition must belong to the catalog ([`state_name`]/[`event_name`]) and
/// be allowed by [`is_allowed`]; the returned names keep report order,
/// without duplicates.
pub fn report_transitions(text: &str) -> Result<Vec<NamedTransition>, TransitionsError> {
    let heading = format!("## {TRANSITIONS_SECTION}");
    let mut found = false;
    let mut named: Vec<NamedTransition> = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if !found {
            found = trimmed == heading;
            continue;
        }
        if ends_section(trimmed) {
            break;
        }
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((change, rest)) = split_first_arrow(trimmed) else {
            continue;
        };
        if mapping_change(change).trim_matches('`').trim().is_empty() {
            continue;
        }
        let Some((state_side, event_side)) = split_first_arrow(rest) else {
            return Err(TransitionsError::MalformedMapping(trimmed.to_string()));
        };
        let (Some(state_token), Some(event_token)) =
            (first_token(state_side), first_token(event_side))
        else {
            return Err(TransitionsError::MalformedMapping(trimmed.to_string()));
        };
        let transition = catalog_transition(&state_token, &event_token, trimmed)?;
        if !named.contains(&transition) {
            named.push(transition);
        }
    }
    if !found {
        return Err(TransitionsError::MissingSection);
    }
    if named.is_empty() {
        return Err(TransitionsError::EmptySection);
    }
    Ok(named)
}
