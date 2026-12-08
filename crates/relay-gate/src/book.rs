//! Gate book: one line per finished run, as an event.
//!
//! `GateFinished` is the fact; `gates.jsonl` is a lightweight projection that
//! `relay-log` writes for the remaining Python readers. The event carries no
//! clock or order: the engine adds them when recording it.

use relay_core::ids::ArbolId;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;

use crate::delivery;
use crate::evidencia::{rojo_real, FilaJuez};
use crate::verdict::{to_result, Verdict};
use crate::{Error, Origin};

/// Stable type name of the event in the record.
pub const KIND: &str = "gate.finished";

/// Days of history the live book keeps; older rows archive on `append`.
pub const RETENTION_DAYS: u64 = 7;
/// Seconds in a day, for the retention cutoff.
const DAY_SECS: u64 = 24 * 60 * 60;
/// Archive next to the live book; hot readers never open it.
pub const ARCHIVE_NAME: &str = "gates-archivo.jsonl";

/// One gate finished over a tree, with verdict and origin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GateFinished {
    /// Gated tree: the only gate identity (`MODULOS.md` §2.3).
    pub tree: ArbolId,
    /// Green, attributed red or missing verdict.
    pub verdict: Verdict,
    /// Full run, cache from another tree or incremental run.
    pub origin: Origin,
    /// Seconds since epoch when the engine recorded the event (retention key).
    ///
    /// Missing on legacy lines (`default`): they archive verbatim on the next
    /// pass, so nothing is ever lost.
    #[serde(default)]
    pub recorded_at: u64,
}

impl GateFinished {
    /// Type name for the event record.
    #[must_use]
    pub const fn kind() -> &'static str {
        KIND
    }
}

/// Seconds since the epoch; zero only when the clock is before it.
fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Whether a raw book line falls inside the retention window.
///
/// The stamp comes from the serialized `recorded_at`; lines without one
/// (legacy or broken) count as old: they archive, never drop.
fn is_recent(line: &str, cutoff: u64) -> bool {
    serde_json::from_str::<serde_json::Value>(line)
        .ok()
        .and_then(|value| value.get("recorded_at")?.as_u64())
        .is_some_and(|stamped| stamped >= cutoff)
}

/// Archive path in the same directory as the live book.
fn archive_next_to(path: &Path) -> std::path::PathBuf {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(ARCHIVE_NAME),
        _ => std::path::PathBuf::from(ARCHIVE_NAME),
    }
}

/// Append-only in-memory book; disk is `relay-log` business.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Book {
    events: Vec<GateFinished>,
}

impl Book {
    /// Empty book.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Rehydrate from already-read events (bridge entry).
    #[must_use]
    pub fn from_events(events: Vec<GateFinished>) -> Self {
        Self { events }
    }

    /// Append an event and return its index (for the notice key).
    ///
    /// Events without a stamp get the current time: only explicit stamps
    /// survive, so a freshly recorded event never archives right away.
    pub fn finish(&mut self, mut event: GateFinished) -> usize {
        if event.recorded_at == 0 {
            event.recorded_at = now_secs();
        }
        self.events.push(event);
        self.events.len() - 1
    }

    /// Events, in arrival order.
    #[must_use]
    pub fn events(&self) -> &[GateFinished] {
        &self.events
    }

    /// Read events from a `.jsonl`; unreadable lines are never guessed.
    pub fn read(path: &Path) -> Result<Self, Error> {
        let file = match File::open(path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::new()),
            Err(e) => {
                return Err(Error::Io {
                    path: path.display().to_string(),
                    reason: e.to_string(),
                })
            }
        };
        let mut events = Vec::new();
        for line in BufReader::new(file).lines() {
            let line = line.map_err(|e| Error::Io {
                path: path.display().to_string(),
                reason: e.to_string(),
            })?;
            if line.trim().is_empty() {
                continue;
            }
            match serde_json::from_str::<GateFinished>(&line) {
                Ok(event) => events.push(event),
                Err(_) => continue, // a verdict is never guessed
            }
        }
        Ok(Self { events })
    }

    /// Append events to the on-disk book, keeping only recent rows live.
    ///
    /// Every call enforces the retention window: rows older than
    /// [`RETENTION_DAYS`] move verbatim to `gates-archivo.jsonl` in the same
    /// directory, and the live file keeps the rest plus the new events.
    /// Unparseable or stampless lines count as old (they archive, never drop).
    /// The archive is written before the live file is replaced, so a crash in
    /// between duplicates at worst and never loses a row. Hot readers only
    /// open the live file.
    pub fn append(&self, path: &Path) -> Result<(), Error> {
        let cutoff = now_secs().saturating_sub(RETENTION_DAYS * DAY_SECS);
        let existing = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => {
                return Err(Error::Io {
                    path: path.display().to_string(),
                    reason: e.to_string(),
                })
            }
        };
        let mut live: Vec<String> = Vec::new();
        let mut old: Vec<String> = Vec::new();
        for line in existing.lines() {
            if line.trim().is_empty() {
                continue;
            }
            if is_recent(line, cutoff) {
                live.push(line.to_string());
            } else {
                old.push(line.to_string());
            }
        }
        for event in &self.events {
            let line = serde_json::to_string(event).map_err(|e| Error::Json {
                reason: e.to_string(),
            })?;
            if event.recorded_at >= cutoff {
                live.push(line);
            } else {
                old.push(line);
            }
        }
        if !old.is_empty() {
            let archive = archive_next_to(path);
            let mut file = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&archive)
                .map_err(|e| Error::Io {
                    path: archive.display().to_string(),
                    reason: e.to_string(),
                })?;
            for line in &old {
                file.write_all(line.as_bytes()).map_err(|e| Error::Io {
                    path: archive.display().to_string(),
                    reason: e.to_string(),
                })?;
                file.write_all(b"\n").map_err(|e| Error::Io {
                    path: archive.display().to_string(),
                    reason: e.to_string(),
                })?;
            }
            file.flush().map_err(|e| Error::Io {
                path: archive.display().to_string(),
                reason: e.to_string(),
            })?;
            file.sync_all().map_err(|e| Error::Io {
                path: archive.display().to_string(),
                reason: e.to_string(),
            })?;
        }
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| Error::Io {
                    path: parent.display().to_string(),
                    reason: e.to_string(),
                })?;
            }
        }
        let mut text = String::new();
        for line in &live {
            text.push_str(line);
            text.push('\n');
        }
        let tmp = path.with_extension("jsonl.tmp");
        fs::write(&tmp, text).map_err(|e| Error::Io {
            path: tmp.display().to_string(),
            reason: e.to_string(),
        })?;
        fs::rename(&tmp, path).map_err(|e| Error::Io {
            path: path.display().to_string(),
            reason: e.to_string(),
        })
    }

    /// Project each event into a lightweight `gates.jsonl` row.
    #[must_use]
    pub fn project(&self) -> Vec<GateRow> {
        self.events.iter().map(GateRow::from_event).collect()
    }

    /// Write the projection (overwrite: it is a view, not a source).
    pub fn project_to(&self, path: &Path) -> Result<(), Error> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| Error::Io {
                    path: parent.display().to_string(),
                    reason: e.to_string(),
                })?;
            }
        }
        let mut text = String::new();
        for row in self.project() {
            text.push_str(&serde_json::to_string(&row).map_err(|e| Error::Json {
                reason: e.to_string(),
            })?);
            text.push('\n');
        }
        fs::write(path, text).map_err(|e| Error::Io {
            path: path.display().to_string(),
            reason: e.to_string(),
        })
    }
}

/// Lightweight `gates.jsonl` row: only what Python readers read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GateRow {
    pub sha: String,
    pub tree: String,
    pub result: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attribution: Option<String>,
    pub failures: Vec<String>,
    pub tests: Count,
    pub mode: String,
}

/// Test count of the projected row.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Count {
    pub ran: usize,
    pub failed: usize,
}

impl GateRow {
    /// Project one event; a red keeps its attribution.
    #[must_use]
    pub fn from_event(event: &GateFinished) -> Self {
        let (attribution, failures) = match &event.verdict {
            Verdict::Red { attribution, tests } => (
                Some(attribution.name().to_string()),
                tests.iter().map(|t| t.as_str().to_string()).collect(),
            ),
            Verdict::NoVerdict { .. } | Verdict::Green => (None, Vec::new()),
        };
        let failed = failures.len();
        let mode = match event.origin {
            Origin::Run => "completa",
            Origin::Cache { .. } => "cache",
            Origin::Incremental { .. } => "incremental",
        };
        Self {
            sha: event.tree.as_str().to_string(),
            tree: event.tree.as_str().to_string(),
            result: to_result(&event.verdict).to_string(),
            attribution,
            failures,
            tests: Count {
                ran: failed,
                failed,
            },
            mode: mode.to_string(),
        }
    }
}

/// Whether a `gates.jsonl` row is a registered verdict (harvestable).
///
/// The queue harvest (`cola_estado::cosechar`) only trusts these: a green row
/// by the single judge (`delivery::green`) lifts to `ok`; a real red
/// (`evidencia::rojo_real`) lifts to `rojo`. Infrastructure rows
/// (`sin-resultados`, `tope`, `error`, …) are never verdicts, so a request
/// without one keeps asking for its retry instead of inventing green.
/// Returns the queue state and the book detail (empty clears the stale one).
#[must_use]
pub fn veredicto_cosechable(fila: &Value) -> Option<(String, String)> {
    let mapa = fila.as_object()?;
    if delivery::green(mapa) {
        return Some(("ok".to_string(), detalle_libro(fila)));
    }
    if rojo_real(&FilaJuez::desde_valor(fila)) {
        return Some(("rojo".to_string(), detalle_libro(fila)));
    }
    None
}

/// Book `motivo`, else `detalle`, else empty (an `ok` clears the stale text).
fn detalle_libro(fila: &Value) -> String {
    fila.get("motivo")
        .or_else(|| fila.get("detalle"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use crate::verdict::{Attribution, TestId};

    fn event() -> GateFinished {
        GateFinished {
            tree: ArbolId::nuevo("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").expect("tree"),
            verdict: Verdict::Red {
                attribution: Attribution::Base,
                tests: vec![TestId::new("mod > two").expect("id")],
            },
            origin: Origin::Run,
            recorded_at: 0,
        }
    }

    #[test]
    fn book_round_trip() {
        let temp = tempfile::tempdir().expect("tempdir");
        let path = temp.path().join("gate.jsonl");
        let mut book = Book::new();
        assert_eq!(book.finish(event()), 0);
        book.append(&path).expect("append");
        assert_eq!(Book::read(&path).expect("read"), book);
    }

    #[test]
    fn projected_red_keeps_attribution() {
        let row = GateRow::from_event(&event());
        assert_eq!(row.attribution.as_deref(), Some("Base"));
        assert_eq!(row.failures, vec!["mod > two".to_string()]);
        assert_eq!(row.mode, "completa");
    }

    #[test]
    fn solo_un_veredicto_real_se_cosecha() {
        let verde = serde_json::json!({"resultado":"ok-incremental","sha":"abc","modo":"incremental",
            "tests":{"corridos":10,"fallidos":0,"errores":0,"saltados":0},"fallos":[]});
        assert_eq!(
            veredicto_cosechable(&verde).map(|(estado, _)| estado),
            Some("ok".to_string())
        );
        let roja = serde_json::json!({"resultado":"rojo","sha":"abc","modo":"completa",
            "salida_por_hilo":true,"duracion_s":5,
            "tests":{"corridos":10,"fallidos":1,"errores":0,"saltados":0},
            "fallos":["m > t"],"motivo":"1 fallo"});
        assert!(matches!(veredicto_cosechable(&roja), Some((estado, _)) if estado == "rojo"));
        let infra = serde_json::json!({"resultado":"rojo","sha":"abc","modo":"incremental",
            "motivo":"sin-resultados","tests":null,"fallos":null});
        assert_eq!(veredicto_cosechable(&infra), None);
    }
}
