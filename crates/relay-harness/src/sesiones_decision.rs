//! `configure` decision and rotation gate (RUST-55).
//!
//! Pure decisions over evidence the bridge gathers: the store, the config
//! and the mailbox stay with the callers. Time comes from the caller too.
#![forbid(unsafe_code)]

use serde_json::Value;
use std::path::Path;

use super::sesiones::{emit, valid_harness, Error, SessionEvent};

/// Rotation gate (PM-SESION-ROTA): over `[topes].pm_rotar_tokens` with the
/// session observably idle, present and unlocked. Fail-closed throughout.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn should_rotate(
    managed: bool,
    is_pm: bool,
    is_po: bool,
    cache_tokens: Option<i64>,
    top_limit: f64,
    state: &str,
    present: bool,
    free: bool,
) -> bool {
    managed
        && is_pm
        && !is_po
        && cache_tokens.is_some_and(|c| (c as f64) > top_limit)
        && state == "inactiva"
        && present
        && free
}

/// `ses` plus word characters, like the `fullmatch` in `configure`.
#[must_use]
pub fn valid_id(sid: &str) -> bool {
    sid.strip_prefix("ses").is_some_and(|rest| {
        !rest.is_empty()
            && rest
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
    })
}

/// Evidence the bridge gathers before asking [`plan`]: store reads and the
/// config stay with the adapter and the caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanEvidence {
    /// The mailbox passes `managed` (PO or PM line).
    pub managed: bool,
    /// Registered id, if the card names one.
    pub previous: Option<String>,
    /// The card is still being created.
    pub creating: bool,
    /// Id the pending creation replaces, if any.
    pub replaces: Option<String>,
    /// `--adoptar` value, if given.
    pub adopt: Option<String>,
    /// `--reemplazar` value, if given.
    pub replace: Option<String>,
    /// The replaced session still exists in the store.
    pub replace_exists: bool,
    /// The replaced session is busy right now.
    pub replace_busy: bool,
    /// The registered session still lives in the checkout.
    pub previous_eligible: bool,
    /// Sessions that read the mailbox (evidence-filtered by eligibility).
    pub eligible_readers: Vec<String>,
    /// Another mailbox already binds the adopted session.
    pub taken: bool,
    /// The adopted session lives in the checkout.
    pub adopt_eligible: bool,
    /// Sessions that read the mailbox, for the error message.
    pub candidates: Vec<String>,
}

/// The `configure` decision: what the bridge executes next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
    /// Keep the registered session.
    Keep { sid: String },
    /// Stage a pending creation (`finish` verifies it once born).
    Stage { sid: String },
    /// Bind the adopted session now.
    Adopt { sid: String },
    /// Refuse with the Python message, verbatim.
    Refuse(String),
}

/// Decides `configure` over evidence. Messages match Python exactly.
pub fn plan(buzon: &str, ev: &PlanEvidence, fresh: &str) -> Plan {
    if !ev.managed {
        return Plan::Refuse("usa el buzón PO o PM-<línea>".to_string());
    }
    if let Some(replace) = &ev.replace {
        let current = ev.previous.clone().unwrap_or_else(|| "ninguno".to_string());
        if Some(replace) != ev.previous.as_ref() && Some(replace) != ev.replaces.as_ref() {
            return Plan::Refuse(format!("el ID actual es {current}, no {replace}"));
        }
        if ev.replace_exists && ev.replace_busy {
            return Plan::Refuse(format!("la sesión {replace} todavía está ocupada"));
        }
    } else if let Some(previous) = &ev.previous {
        if !ev.creating {
            if let Some(adopt) = &ev.adopt {
                if adopt != previous {
                    return Plan::Refuse(format!(
                        "{buzon} ya tiene {previous}. Para cambiarlo usa --reemplazar {previous}"
                    ));
                }
            }
            if !ev.previous_eligible {
                return Plan::Refuse(format!(
                    "{buzon} apunta a {previous}, que ya no está disponible o no vive en el \
                     checkout principal. Usa --reemplazar {previous} con el nuevo ID"
                ));
            }
            return Plan::Keep {
                sid: previous.clone(),
            };
        }
    }
    if let Some(adopt) = &ev.adopt {
        if !valid_id(adopt) || !ev.candidates.contains(adopt) {
            return Plan::Refuse(format!("{adopt} no acredita una lectura del buzón {buzon}"));
        }
        if !ev.adopt_eligible {
            return Plan::Refuse(format!(
                "{adopt} no vive en el checkout principal de la app (o está archivada): \
                 crea una nueva con --repo <checkout principal>"
            ));
        }
        if ev.taken {
            return Plan::Refuse(format!("{adopt} ya está registrado para otro buzón"));
        }
        if ev.creating && ev.previous.as_ref() != Some(adopt) && ev.replace.is_none() {
            let previous = ev.previous.clone().unwrap_or_default();
            return Plan::Refuse(format!(
                "hay un alta pendiente para {previous}. Usa --reemplazar {previous}"
            ));
        }
        return Plan::Adopt { sid: adopt.clone() };
    }
    if ev.previous.is_none() && !ev.eligible_readers.is_empty() {
        return Plan::Refuse(format!(
            "hay sesiones existentes. Usa --adoptar con el ID verificado: {}",
            ev.eligible_readers.join(" ")
        ));
    }
    let retry = ev.creating && (ev.replace.is_none() || ev.replaces == ev.replace);
    Plan::Stage {
        sid: if retry {
            ev.previous.clone().unwrap_or_else(|| fresh.to_string())
        } else {
            fresh.to_string()
        },
    }
}

/// Pending card for a staged creation, same shape as Python.
#[must_use]
pub fn stage_card(
    harness: &str,
    sid: &str,
    replace: Option<&str>,
    replaces: Option<&str>,
) -> Value {
    serde_json::json!({
        "creating": true,
        "harness": harness,
        "id": sid,
        "replaces": replace.or(replaces),
    })
}

/// Verifies a staged creation and binds it, emitting `Rotated` on relevo.
/// `Err` matches the Python `RuntimeError` verbatim.
pub fn finish(
    root: &Path,
    buzon: &str,
    harness: &str,
    sid: &str,
    replace: Option<&str>,
    eligible_now: bool,
    at: &str,
) -> Result<(), Error> {
    if !eligible_now {
        return Err(Error::Rejected(format!(
            "alta pendiente para {sid}. Repite el mismo comando para verificarla"
        )));
    }
    match replace {
        Some(previous) => emit(
            root,
            &SessionEvent::Rotated {
                buzon: buzon.to_string(),
                previous: previous.to_string(),
                next: sid.to_string(),
                harness: harness.to_string(),
                at: at.to_string(),
            },
        ),
        None => emit(
            root,
            &SessionEvent::Registered {
                buzon: buzon.to_string(),
                session: sid.to_string(),
                harness: harness.to_string(),
                at: at.to_string(),
            },
        ),
    }
}

/// Binds a hook-registered session, emitting `Registered`.
pub fn register(
    root: &Path,
    buzon: &str,
    harness: &str,
    sid: &str,
    own: &str,
    at: &str,
) -> Result<Value, Error> {
    if harness == own {
        return Err(Error::Rejected(format!(
            "{buzon}: {own} se registra con relay wake --pm, no con registrar"
        )));
    }
    if !valid_harness(harness) {
        return Err(Error::Rejected(format!(
            "harness invalido '{harness}': usa el nombre del puerto registrado"
        )));
    }
    if sid.is_empty() {
        return Err(Error::Rejected(
            "falta el id de sesion (--sesion)".to_string(),
        ));
    }
    let event = SessionEvent::Registered {
        buzon: buzon.to_string(),
        session: sid.to_string(),
        harness: harness.to_string(),
        at: at.to_string(),
    };
    emit(root, &event)?;
    Ok(serde_json::json!({"harness": harness, "id": sid}))
}
