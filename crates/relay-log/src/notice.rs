//! Single notice stores in `eventos.db` (FUENTE-UNICA-S7): the finished-dev
//! marks and the consultable estado notices, keyed like the motor needs
//! them instead of scanned by text.
//!
//! This replaces two retired files: `.lanzar/.aviso-dev` (one sid per line,
//! the finished-dev dedup) becomes the `aviso_dev` table, and
//! `.sesiones/estado-avisos.jsonl` (the consultable `estado` constancy the
//! PO hook reads) becomes the `estado_avisos` table keyed by
//! (clase, objeto, head) — M-4212/#1593: `status_notice_sent` stops
//! scanning the file by text. Each `import_*` moves the retired rows once
//! and removes the file; every later call answers from the table. Like the
//! `buzon` facts, rows here never pass through the request state machine
//! and never touch a projection: this module is the only writer.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use rusqlite::{params, Connection};

use crate::Error;

/// When the retired `.lanzar/.aviso-dev` file lived next to the queue.
fn legacy_dev_marks(inbox: &Path) -> PathBuf {
    inbox.join(".lanzar").join(".aviso-dev")
}

/// When the retired `.sesiones/estado-avisos.jsonl` file lived next to the inbox.
fn legacy_state_file(inbox: &Path) -> PathBuf {
    inbox
        .parent()
        .unwrap_or(inbox)
        .join(".sesiones")
        .join("estado-avisos.jsonl")
}

/// Sids the finished-dev pass already notified, oldest mark first.
pub fn dev_marks(base: &Connection) -> Result<BTreeSet<String>, Error> {
    let mut stmt = base.prepare("SELECT sesion FROM aviso_dev ORDER BY rowid")?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
    rows.collect::<Result<BTreeSet<_>, _>>()
        .map_err(Error::Sql)
}

/// Records `sesion` as notified; false when it already was.
pub fn mark_dev(base: &Connection, sesion: &str, ts: &str) -> Result<bool, Error> {
    let n = base.execute(
        "INSERT OR IGNORE INTO aviso_dev(sesion, ts) VALUES(?1, ?2)",
        params![sesion, ts],
    )?;
    Ok(n > 0)
}

/// Moves the retired `.aviso-dev` sids into the table once, then removes
/// the file. Returns how many sids the file held.
pub fn import_dev_marks(base: &Connection, inbox: &Path) -> Result<usize, Error> {
    let path = legacy_dev_marks(inbox);
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let mut n = 0;
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let _ = mark_dev(base, line, "");
        n += 1;
    }
    if path.is_file() {
        let _ = std::fs::remove_file(&path);
    }
    Ok(n)
}

/// Notified sids for `inbox`: the table when the database exists (moving
/// the retired file in once), else the retired file itself.
#[must_use]
pub fn devs_notified(inbox: &Path) -> BTreeSet<String> {
    let Some(base) = crate::connect_if_present(&crate::ruta_db(inbox)) else {
        return std::fs::read_to_string(legacy_dev_marks(inbox))
            .unwrap_or_default()
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
    };
    let _ = import_dev_marks(&base, inbox);
    dev_marks(&base).unwrap_or_default()
}

/// One consultable estado notice, keyed by (clase, objeto, head).
pub struct StateNotice<'a> {
    pub clase: &'a str,
    pub objeto: &'a str,
    pub head: &'a str,
    pub texto: &'a str,
    pub ticket: Option<&'a str>,
    pub pr: Option<i64>,
    pub ts: &'a str,
}

/// Records one consultable estado notice under (clase, objeto, head);
/// false when that key already went out.
pub fn record_state(base: &Connection, aviso: &StateNotice<'_>) -> Result<bool, Error> {
    let n = base.execute(
        "INSERT OR IGNORE INTO estado_avisos(clase, objeto, head, texto, ticket, pr, ts)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            aviso.clase,
            aviso.objeto,
            aviso.head,
            aviso.texto,
            aviso.ticket,
            aviso.pr,
            aviso.ts
        ],
    )?;
    Ok(n > 0)
}

/// Whether (clase, objeto, head) already went out.
pub fn state_sent(
    base: &Connection,
    clase: &str,
    objeto: &str,
    head: &str,
) -> Result<bool, Error> {
    let found: Option<String> = base
        .query_row(
            "SELECT clase FROM estado_avisos WHERE clase = ?1 AND objeto = ?2 AND head = ?3",
            params![clase, objeto, head],
            |row| row.get(0),
        )
        .ok();
    Ok(found.is_some())
}

/// Every recorded estado notice text with its stamp, oldest first.
pub fn state_texts(base: &Connection) -> Result<Vec<(String, String)>, Error> {
    let mut stmt = base.prepare("SELECT texto, ts FROM estado_avisos ORDER BY rowid")?;
    let rows = stmt.query_map([], |row| {
        let texto: String = row.get(0)?;
        let ts: String = row.get(1)?;
        Ok((texto, ts))
    })?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(Error::Sql)
}

/// The `[pr:repo#N@head]` token of a legacy estado line, if it names one.
fn token_key(texto: &str) -> Option<(String, String)> {
    let start = texto.find("[pr:")? + 4;
    let rest = texto.get(start..)?;
    let end = rest.find(']')?;
    let token = rest.get(..end)?;
    let (repo_pr, head) = token.rsplit_once('@')?;
    let (repo, pr) = repo_pr.rsplit_once('#')?;
    if repo.is_empty() || pr.is_empty() || head.is_empty() {
        return None;
    }
    if pr.parse::<u64>().is_err() {
        return None;
    }
    Some((format!("{repo}#{pr}"), head.to_string()))
}

/// Moves the retired `estado-avisos.jsonl` rows into the table once, then
/// removes the file. Token rows key by the `[pr:repo#N@head]` token each
/// `[estado]` line carries; rows without a token keep their text under a
/// synthetic `legacy-{line}` head the key lookup never queries (real heads
/// are SHAs), so no legacy text is lost for the metrics reader.
pub fn import_state_notices(base: &Connection, inbox: &Path) -> Result<usize, Error> {
    let path = legacy_state_file(inbox);
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let mut n = 0;
    for (i, line) in text.lines().enumerate() {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let texto = value
            .get("texto")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if texto.trim().is_empty() {
            continue;
        }
        let ticket = value
            .get("ticket")
            .and_then(|v| v.as_str())
            .filter(|t| !t.is_empty());
        let pr = value.get("pr").and_then(|v| v.as_i64());
        let ts = value
            .get("desde")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let (objeto, head) = token_key(texto).unwrap_or_else(|| {
            (
                ticket.unwrap_or("").to_string(),
                format!("legacy-{i}"),
            )
        });
        let _ = record_state(
            base,
            &StateNotice {
                clase: "estado",
                objeto: &objeto,
                head: &head,
                texto,
                ticket,
                pr,
                ts,
            },
        );
        n += 1;
    }
    if path.is_file() {
        let _ = std::fs::remove_file(&path);
    }
    Ok(n)
}

/// Whether (clase, objeto, head) already went out for `inbox`: the table
/// when the database exists (moving the retired file in once), else the
/// retired file scanned by token, like before the cut.
#[must_use]
pub fn state_notice_sent(inbox: &Path, clase: &str, objeto: &str, head: &str) -> bool {
    if clase != "estado" {
        return false;
    }
    let Some(base) = crate::connect_if_present(&crate::ruta_db(inbox)) else {
        let token = format!("[pr:{objeto}@{head}]");
        return std::fs::read_to_string(legacy_state_file(inbox))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .filter_map(|v| v.get("texto")?.as_str().map(str::to_string))
            .any(|texto| texto.contains(&token) && texto.starts_with("[estado]"));
    };
    let _ = import_state_notices(&base, inbox);
    state_sent(&base, clase, objeto, head).unwrap_or(false)
}

/// Estado notice texts with their stamp values for `inbox`: the table when
/// the database exists (moving the retired file in once), else the retired
/// file itself. A missing stamp reads as null, like a row without `desde`.
#[must_use]
pub fn estado_texts(inbox: &Path) -> Vec<(String, serde_json::Value)> {
    let stamp = |ts: &str| {
        if ts.is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::Value::String(ts.to_string())
        }
    };
    let Some(base) = crate::connect_if_present(&crate::ruta_db(inbox)) else {
        return std::fs::read_to_string(legacy_state_file(inbox))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .filter_map(|v| {
                let texto = v.get("texto")?.as_str()?.to_string();
                let ts = v.get("desde").cloned().unwrap_or(serde_json::Value::Null);
                Some((texto, ts))
            })
            .collect();
    };
    let _ = import_state_notices(&base, inbox);
    state_texts(&base)
        .unwrap_or_default()
        .into_iter()
        .map(|(texto, ts)| (texto, stamp(&ts)))
        .collect()
}
