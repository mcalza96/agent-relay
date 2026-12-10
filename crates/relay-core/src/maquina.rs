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
//! `proyectar_recibo`); every other crate reads through `consultas` or the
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
         The motor writes through it (`registrar`, `proyectar_recibo`); every \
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
