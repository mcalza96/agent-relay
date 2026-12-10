//! Session registry as events with a file projection (RUST-55).
//!
//! Ports `wakeup/sessions.py` and the registry half of `wakeup/wake.py`:
//! every mailbox binding change is a [`SessionEvent`] appended to the log,
//! and the `.pm-sessions.json` file is its projection. Reads come from the
//! file; the log is audit. Locks stay in Python (`locked`, same as the wake
//! nucleus keeps `candado_buzon` there): every writer here replaces the file
//! atomically, so a lock held across bridge calls still excludes.
//!
//! Evidence in, decisions out: the harness store, the config and the mailbox
//! stay with the callers (the adapter owns its store in RUST-91B); this
//! module only folds what they hand over. Time comes from the caller too.
#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Registry projection: mailbox to its binding, same name as Python.
pub const REGISTRY: &str = ".pm-sessions.json";
/// Audit of every binding change, one JSON object per line.
pub const EVENT_LOG: &str = ".pm-sesiones.jsonl";

/// What went wrong reading or writing the registry.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// File system failure carrying its path.
    #[error("session registry io at {path}: {cause}")]
    Io { path: String, cause: String },
    /// The projection file is not a JSON object.
    #[error("session registry at {path} is not a JSON object: {cause}")]
    Corrupt { path: String, cause: String },
    /// A caller broke a rule; the message matches the Python `ValueError`.
    #[error("{0}")]
    Rejected(String),
}

/// One binding change. The projection file is folded from these.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event")]
pub enum SessionEvent {
    /// A mailbox binds a session (hook registration or `--pm` configure).
    Registered {
        buzon: String,
        session: String,
        harness: String,
        at: String,
    },
    /// A token-capped PM moves to a new session; the old id stays in store.
    Rotated {
        buzon: String,
        previous: String,
        next: String,
        harness: String,
        at: String,
    },
}

/// Path of the projection file under the inbox.
#[must_use]
pub fn registry_path(root: &Path) -> PathBuf {
    root.join(REGISTRY)
}

/// Path of the event log under the inbox.
#[must_use]
pub fn event_log_path(root: &Path) -> PathBuf {
    root.join(EVENT_LOG)
}

/// Reads the projection; a missing file reads empty, like Python.
pub fn load(root: &Path) -> Result<BTreeMap<String, Value>, Error> {
    let path = registry_path(root);
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(e) => {
            return Err(Error::Io {
                path: path.display().to_string(),
                cause: e.to_string(),
            });
        }
    };
    serde_json::from_str(&text).map_err(|e| Error::Corrupt {
        path: path.display().to_string(),
        cause: e.to_string(),
    })
}

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Replaces the projection atomically (temp file plus rename, fsynced).
pub fn save(root: &Path, records: &BTreeMap<String, Value>) -> Result<(), Error> {
    let path = registry_path(root);
    let tmp = path.with_extension(format!(
        "json.tmp.{}.{}",
        std::process::id(),
        TMP_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let mut text = serde_json::to_string_pretty(records).map_err(|e| Error::Corrupt {
        path: path.display().to_string(),
        cause: e.to_string(),
    })?;
    text.push('\n');
    std::fs::write(&tmp, text).map_err(|e| Error::Io {
        path: tmp.display().to_string(),
        cause: e.to_string(),
    })?;
    std::fs::rename(&tmp, &path).map_err(|e| Error::Io {
        path: path.display().to_string(),
        cause: e.to_string(),
    })?;
    Ok(())
}

/// Folds one event into the projection (the registry file after `emit`).
pub fn project(records: &mut BTreeMap<String, Value>, event: &SessionEvent) {
    match event {
        SessionEvent::Registered {
            buzon,
            session,
            harness,
            ..
        } => {
            records.insert(
                buzon.clone(),
                serde_json::json!({"harness": harness, "id": session}),
            );
        }
        SessionEvent::Rotated {
            buzon,
            next,
            harness,
            ..
        } => {
            records.insert(
                buzon.clone(),
                serde_json::json!({"harness": harness, "id": next}),
            );
        }
    }
}

/// Appends the event to the log and folds it into the projection file.
pub fn emit(root: &Path, event: &SessionEvent) -> Result<(), Error> {
    let path = event_log_path(root);
    let mut line = serde_json::to_string(event).map_err(|e| Error::Corrupt {
        path: path.display().to_string(),
        cause: e.to_string(),
    })?;
    line.push('\n');
    append_line(&path, &line)?;
    let mut records = load(root)?;
    project(&mut records, event);
    save(root, &records)
}

fn append_line(path: &Path, line: &str) -> Result<(), Error> {
    use std::io::Write as _;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| Error::Io {
            path: path.display().to_string(),
            cause: e.to_string(),
        })?;
    file.write_all(line.as_bytes()).map_err(|e| Error::Io {
        path: path.display().to_string(),
        cause: e.to_string(),
    })?;
    Ok(())
}

/// Python truthiness over a registry field (`creating` flag and friends).
#[must_use]
pub fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) | Some(Value::Bool(false)) => false,
        Some(Value::Number(n)) => n.as_i64() != Some(0) && n.as_f64() != Some(0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
        Some(Value::Bool(true)) => true,
    }
}

/// Entry id when it names a session (`""` and missing read `None`).
#[must_use]
pub fn entry_id(entry: &Value) -> Option<&str> {
    match entry {
        Value::String(s) if !s.is_empty() => Some(s),
        Value::Object(m) => m
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty()),
        _ => None,
    }
}

/// Normalizes one entry in place: plain ids name the own harness, id cards
/// without harness gain it. Mirrors `migrar`'s first loop exactly.
pub fn normalize_entry(entry: &mut Value, own: &str) {
    match entry {
        Value::String(s) if !s.is_empty() => {
            *entry = serde_json::json!({"harness": own, "id": s});
        }
        Value::Object(m)
            if m.get("id")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty())
                && !m.contains_key("harness") =>
        {
            m.insert("harness".to_string(), Value::String(own.to_string()));
        }
        _ => {}
    }
}

/// A legacy `.*-sessions.json` row already attributed to a mailbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegacyRow {
    /// Mailbox with whitespace folded, like `inbox.plain`.
    pub plain: String,
    /// Harness from the file stem (`pm` already mapped to the own one).
    pub harness: String,
    /// Session id, never empty and never under creation.
    pub sid: String,
    /// File mtime in ms: the newest file wins each mailbox.
    pub mtime_ms: i64,
}

/// Merges legacy rows (newest first) over the normalized projection.
/// Returns whether anything changed; saving and deleting stay with the
/// caller, which also gathers the rows (it owns the mailbox spelling).
pub fn merge_legacy(
    records: &mut BTreeMap<String, Value>,
    own: &str,
    legacy: &[LegacyRow],
) -> bool {
    for entry in records.values_mut() {
        normalize_entry(entry, own);
    }
    let before = records.clone();
    let mut rows = legacy.to_vec();
    rows.sort_by_key(|a| std::cmp::Reverse(a.mtime_ms));
    for row in &rows {
        if !records.contains_key(&row.plain) {
            records.insert(
                row.plain.clone(),
                serde_json::json!({"harness": row.harness, "id": row.sid}),
            );
        }
    }
    *records != before
}

/// How a mailbox resolves: its harness and session, no binding, or a
/// blank card. Only a missing entry falls back to the config (`ficha`);
/// a blank card resolves to nothing, like Python.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolved {
    /// Harness and session id of the binding.
    Pair { harness: String, sid: String },
    /// No entry at all: the caller falls back to the config.
    Missing,
    /// A blank card (plain empty or dict without id): resolves to nothing.
    Blank,
}

/// `(harness, sid)` of the mailbox. Plain ids name the own harness.
/// Matches `wake.resolver` before its config fallback.
#[must_use]
pub fn resolve(records: &BTreeMap<String, Value>, buzon: &str, own: &str) -> Resolved {
    match records.get(buzon) {
        Some(Value::String(s)) if !s.is_empty() => Resolved::Pair {
            harness: own.to_string(),
            sid: s.clone(),
        },
        Some(Value::Object(m)) => match m.get("id").and_then(Value::as_str) {
            Some(sid) if !sid.is_empty() => Resolved::Pair {
                harness: m
                    .get("harness")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(own)
                    .to_string(),
                sid: sid.to_string(),
            },
            _ => Resolved::Blank,
        },
        Some(_) => Resolved::Blank,
        None => Resolved::Missing,
    }
}

/// Session id of the mailbox on that harness, or `None` (EJEC-0H).
/// Plain ids only count for the own harness; creating cards never count.
#[must_use]
pub fn session(
    records: &BTreeMap<String, Value>,
    buzon: &str,
    harness: &str,
    own: &str,
) -> Option<String> {
    match records.get(buzon) {
        Some(Value::String(s)) if harness == own && !s.is_empty() => Some(s.clone()),
        Some(Value::Object(m)) => {
            let card_harness = m.get("harness").and_then(Value::as_str).unwrap_or(own);
            if truthy(m.get("creating")) || card_harness != harness {
                return None;
            }
            entry_id(&Value::Object(m.clone())).map(str::to_string)
        }
        _ => None,
    }
}

/// Live session of the mailbox: entry id when set, unflagged and eligible.
#[must_use]
pub fn current_id(entry: Option<&Value>, eligible: bool) -> Option<String> {
    let entry = entry?;
    if truthy(entry.get("creating")) || !eligible {
        return None;
    }
    entry_id(entry).map(str::to_string)
}

/// The PM session lives in the app checkout: a git tree whose declared
/// gestion resolves to this inbox. Evidence comes from the config owner.
#[must_use]
pub fn is_home(has_git: bool, declared_inbox: Option<&str>, root: &Path) -> bool {
    if !has_git {
        return false;
    }
    let Some(inbox) = declared_inbox else {
        return false;
    };
    let (Ok(a), Ok(b)) = (std::fs::canonicalize(inbox), std::fs::canonicalize(root)) else {
        return false;
    };
    a == b
}

/// Lowercase letter, then lowercase letters, digits or dashes (`HARNESS_RE`).
#[must_use]
pub fn valid_harness(harness: &str) -> bool {
    let mut chars = harness.chars();
    match chars.next() {
        Some(c) if c.is_ascii_lowercase() => {}
        _ => return false,
    }
    harness[1..]
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}
