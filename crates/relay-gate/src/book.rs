//! Gate book: one line per finished run, as an event.
//!
//! `GateFinished` is the fact; `gates.jsonl` is a lightweight projection that
//! `relay-log` writes for the remaining Python readers. The event carries no
//! clock or order: the engine adds them when recording it.

use relay_core::ids::ArbolId;
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;

use crate::verdict::{to_result, Verdict};
use crate::{Error, Origin};

/// Stable type name of the event in the record.
pub const KIND: &str = "gate.finished";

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
}

impl GateFinished {
    /// Type name for the event record.
    #[must_use]
    pub const fn kind() -> &'static str {
        KIND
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
    pub fn finish(&mut self, event: GateFinished) -> usize {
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

    /// Append events to the on-disk book, one per line.
    pub fn append(&self, path: &Path) -> Result<(), Error> {
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(|e| Error::Io {
                path: path.display().to_string(),
                reason: e.to_string(),
            })?;
        for event in &self.events {
            let line = serde_json::to_string(event).map_err(|e| Error::Json {
                reason: e.to_string(),
            })?;
            file.write_all(line.as_bytes()).map_err(|e| Error::Io {
                path: path.display().to_string(),
                reason: e.to_string(),
            })?;
            file.write_all(b"\n").map_err(|e| Error::Io {
                path: path.display().to_string(),
                reason: e.to_string(),
            })?;
        }
        Ok(())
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
}
