//! Session sweep decisions (PY-RESIDUO-SWEEP): ports the pure selection
//! policy of the deleted `scripts/sweep/watch.py` (`barrer_forms_colgados`,
//! `reap_borrados`) and `scripts/core/sweep_primitives.py` (`iso_a_ms`).
//!
//! Same shape as [`crate::mantencion`]: only the decisions move here —
//! which hung forms to cancel or only report, and which finished devs and
//! replaced PMs the reap may archive and delete. The effects stay with
//! the caller: no native harness op cancels a question or archives a
//! session yet, and the Python `--reap` entrypoint that drove them was
//! cut in PY-CUT-OPENCODE R2, so the harness questions arrive injected
//! (session list, states, question lists, current-per-mailbox map) and
//! the caller performs the cancel/archive/delete/notify steps. What is
//! fixed here, test by test, is the policy the Python tests pinned down:
//! a form with no clock proves nothing, an unmanaged session is reported
//! but never cancelled, nothing recent or busy is reaped, and a replaced
//! PM with a live child survives.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use crate::despertar_cuota::parsear_iso;

/// A question form older than this (minutes) on a busy session is hung.
pub const FORM_LIMIT_MIN: f64 = 5.0;

/// Dedup marks file (one key per line) at the mailbox root.
pub const FORM_MARK: &str = ".form-colgado-avisado";

const MS_PER_MIN: f64 = 60_000.0;

/// Epoch milliseconds of an ISO timestamp from the harness, or `None`
/// when there is no clock to measure (missing, empty or unparseable).
/// Ports `sweep_primitives.iso_a_ms`, reusing the shared ISO parser
/// instead of growing a second one; like Python's `int(ts * 1000)`, the
/// fraction truncates toward zero.
#[must_use]
pub fn iso_to_ms(iso: Option<&str>) -> Option<i64> {
    let text = iso.filter(|s| !s.is_empty())?;
    parsear_iso(text).map(|s| (s * 1000.0) as i64)
}

/// One harness session as the sweep sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionInfo {
    pub id: String,
    pub mailbox: Option<String>,
    pub role: Option<String>,
    pub parent: Option<String>,
}

/// Activity of one session: busy right now, and when the current turn
/// started (ISO), when the harness reports one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionState {
    pub busy: bool,
    pub since_iso: Option<String>,
}

/// One pending question form of a busy session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormInfo {
    pub id: Option<String>,
    pub since_iso: Option<String>,
}

/// What listing the questions of one session yielded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormList {
    List(Vec<FormInfo>),
    /// The harness cannot list questions: the sweep declares it and
    /// stops (`forms omitidos: sin soporte preguntas (...)`).
    Unsupported(String),
    /// One session failed to list; the sweep reports it and moves on.
    Failed(String),
}

/// One hung-form outcome, in sweep order.
#[derive(Debug, Clone, PartialEq)]
pub enum HungForm {
    /// Managed session (dev role or registered PM): cancel the question
    /// without interrupting the turn, deliver unread mail, notify.
    Cancel {
        session: String,
        mailbox: String,
        form: String,
        minutes: f64,
        key: String,
    },
    /// No dev/PM role resolves: never cancel; notify PO and owner only.
    NotifyOnly {
        session: String,
        mailbox: String,
        form: String,
        minutes: f64,
        key: String,
    },
    /// Listing this session's questions failed.
    ListFailed { session: String, message: String },
    /// The harness does not support the listing at all.
    Omitted { message: String },
}

/// Dedup key of a cancelled form, as written to [`FORM_MARK`].
#[must_use]
pub fn cancel_key(session: &str, form: &str) -> String {
    format!("cancelado {session} {form}")
}

/// Dedup key of a reported-but-not-cancelled form.
#[must_use]
pub fn no_role_key(session: &str, form: &str) -> String {
    format!("sin-rol {session} {form}")
}

/// Marks already recorded at the mailbox root; a missing file is empty.
#[must_use]
pub fn seen_marks(root: &Path) -> BTreeSet<String> {
    std::fs::read_to_string(root.join(FORM_MARK))
        .map(|text| {
            text.lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Appends dedup keys to the marks file; write failures are swallowed,
/// exactly as the Python sweep swallowed `OSError` there.
pub fn append_marks(root: &Path, keys: &[String]) {
    use std::io::Write;
    if keys.is_empty() {
        return;
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(root.join(FORM_MARK))
    {
        for key in keys {
            let _ = writeln!(file, "{key}");
        }
    }
}

/// The hung forms of one sweep, in session order.
///
/// Only busy sessions can hang. A form is a candidate at
/// [`FORM_LIMIT_MIN`] minutes or older; no clock (or no form id) proves
/// nothing and is skipped. `registered` holds the ids of the main
/// registered sessions (never cancelled by role alone, always managed);
/// a dev role manages itself. Keys already in `seen` are not repeated.
#[must_use]
pub fn hung_forms(
    sessions: &[SessionInfo],
    state: &dyn Fn(&str) -> Option<SessionState>,
    forms: &dyn Fn(&str) -> FormList,
    registered: &BTreeSet<String>,
    seen: &BTreeSet<String>,
    now_ms: i64,
) -> Vec<HungForm> {
    let mut out = Vec::new();
    for session in sessions {
        if session.id.is_empty() {
            continue;
        }
        let Some(st) = state(&session.id) else {
            continue;
        };
        if !st.busy {
            continue;
        }
        let listed = match forms(&session.id) {
            FormList::List(list) => list,
            FormList::Unsupported(message) => {
                return vec![HungForm::Omitted { message }];
            }
            FormList::Failed(message) => {
                out.push(HungForm::ListFailed {
                    session: session.id.clone(),
                    message,
                });
                continue;
            }
        };
        let mailbox = session
            .mailbox
            .clone()
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| "?".to_string());
        let managed = registered.contains(&session.id) || session.role.as_deref() == Some("dev");
        for form in listed {
            let (Some(fid), Some(since)) =
                (form.id.as_deref(), iso_to_ms(form.since_iso.as_deref()))
            else {
                continue;
            };
            if fid.is_empty() {
                continue;
            }
            let minutes = (now_ms - since) as f64 / MS_PER_MIN;
            if minutes < FORM_LIMIT_MIN {
                continue;
            }
            if managed {
                let key = cancel_key(&session.id, fid);
                if !seen.contains(&key) {
                    out.push(HungForm::Cancel {
                        session: session.id.clone(),
                        mailbox: mailbox.clone(),
                        form: fid.to_string(),
                        minutes,
                        key,
                    });
                }
            } else {
                let key = no_role_key(&session.id, fid);
                if !seen.contains(&key) {
                    out.push(HungForm::NotifyOnly {
                        session: session.id.clone(),
                        mailbox: mailbox.clone(),
                        form: fid.to_string(),
                        minutes,
                        key,
                    });
                }
            }
        }
    }
    out
}

/// One processed, idle dev the reap may archive and delete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DevReap {
    pub session: String,
    pub mailbox: String,
}

/// One replaced PM session the reap may archive and delete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PmReap {
    pub mailbox: String,
    pub session: String,
    pub replaced_by: String,
}

/// The reap plan of one sweep: finished devs first (session order), then
/// replaced PMs (mailbox order). Dry-run or not is the caller's choice;
/// the plan is the same either way.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReapPlan {
    pub devs: Vec<DevReap>,
    pub replaced_pms: Vec<PmReap>,
}

/// Which sessions `reap_borrados` may delete, given the harness view.
///
/// Devs: in `processed` (`.aviso-dev`, written by the native finished-dev
/// notice), known to this mailbox or to the launch log, not busy and
/// without activity inside `inactivity_min`. PMs: bound to a mailbox whose
/// current session is another one, not current anywhere (protected), not
/// busy, not recent, and with no live dev child — a child is alive when
/// busy, recent, or unprocessed while a dev or launched. `current` maps
/// mailbox to its current session; mailboxes without a current session
/// yield no PM candidates. The mailbox of a dev falls back to its launch
/// record, then to `po_mailbox`.
/// The harness view one reap decision reads.
pub struct ReapView<'a> {
    pub sessions: &'a [SessionInfo],
    pub state: &'a dyn Fn(&str) -> Option<SessionState>,
    pub processed: &'a BTreeSet<String>,
    pub launched: &'a HashMap<String, String>,
    pub current: &'a BTreeMap<String, String>,
    pub po_mailbox: &'a str,
    pub now_ms: i64,
    pub inactivity_min: f64,
}

#[must_use]
pub fn reap_plan(view: &ReapView) -> ReapPlan {
    let ReapView {
        sessions,
        state,
        processed,
        launched,
        current,
        po_mailbox,
        now_ms,
        inactivity_min,
    } = view;
    let sessions: &[SessionInfo] = sessions;
    let processed: &BTreeSet<String> = processed;
    let launched: &HashMap<String, String> = launched;
    let current: &BTreeMap<String, String> = current;
    let now_ms: i64 = *now_ms;
    let inactivity_min: f64 = *inactivity_min;
    let busy = |sid: &str| state(sid).is_some_and(|st| st.busy);
    let recent = |sid: &str| match state(sid).and_then(|st| iso_to_ms(st.since_iso.as_deref())) {
        Some(since) => ((now_ms - since) as f64) < inactivity_min * MS_PER_MIN,
        None => false,
    };
    let known: BTreeMap<&str, &SessionInfo> = sessions
        .iter()
        .filter(|s| !s.id.is_empty())
        .map(|s| (s.id.as_str(), s))
        .collect();
    let has_live_child = |parent: &str| {
        sessions.iter().any(|child| {
            child.parent.as_deref() == Some(parent)
                && !child.id.is_empty()
                && (busy(&child.id)
                    || recent(&child.id)
                    || (!processed.contains(&child.id)
                        && (child.role.as_deref() == Some("dev")
                            || launched.contains_key(&child.id))))
        })
    };

    let mut plan = ReapPlan::default();
    for sid in processed {
        if !known.contains_key(sid.as_str()) && !launched.contains_key(sid) {
            continue;
        }
        if state(sid).is_none() || busy(sid) || recent(sid) {
            continue;
        }
        let mailbox = known
            .get(sid.as_str())
            .and_then(|s| s.mailbox.clone())
            .filter(|m| !m.is_empty())
            .or_else(|| launched.get(sid).cloned())
            .unwrap_or_else(|| po_mailbox.to_string());
        plan.devs.push(DevReap {
            session: sid.clone(),
            mailbox,
        });
    }

    let mut protected: BTreeSet<&str> = current
        .values()
        .map(String::as_str)
        .filter(|v| !v.is_empty())
        .collect();
    for (mailbox, new_current) in current {
        if new_current.is_empty() {
            continue;
        }
        for session in sessions {
            let old = session.id.as_str();
            if old.is_empty()
                || session.mailbox.as_deref() != Some(mailbox.as_str())
                || old == new_current.as_str()
                || protected.contains(old)
                || busy(old)
                || recent(old)
                || has_live_child(old)
            {
                continue;
            }
            plan.replaced_pms.push(PmReap {
                mailbox: mailbox.clone(),
                session: old.to_string(),
                replaced_by: new_current.clone(),
            });
            protected.insert(old);
        }
    }
    plan
}
