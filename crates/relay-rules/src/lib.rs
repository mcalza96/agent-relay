//! Process rules over a parsed [`Ticket`] (epic-rust, RUST-43).
//!
//! Pure rule half of `scripts/worktree/prefirma.py`, `scripts/worktree/pr_boundary.py`
//! (Files/neto half), `scripts/gate/runner.py` (`_candados_borrados` decision,
//! `_rojo_sin_fix` pre-execution routing) and `scripts/gate/boundary.py`
//! (`archivos_nucleo`, `parse_deuda`). Git, clocks and thresholds stay
//! caller-side (the Python bridge gathers, like `relay-gate::candados`):
//! every function here is pure over the inputs it receives.
//!
//! The only parser is [`Ticket::parsear`]: ticket fields scattered over
//! regexes (`_es_epic_rust`, `_clase_bug`) become one typed value.
#![forbid(unsafe_code)]

pub mod capacidades;
pub mod deuda;
pub mod diff;
pub mod files;
pub mod layout_py;
pub mod locks;
pub mod presign;
pub(crate) mod pylit;
pub mod red;
pub mod scan;
pub mod scopes;
pub mod stmts;
pub mod ticket;
pub mod token;
pub mod trailer;

use serde::{Deserialize, Serialize};

/// A process finding: the rule that fired and the literal detail.
///
/// Details keep the exact Python wording (operation runs in Spanish);
/// identifiers and structure are English (RUST-IDIOMA).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hallazgo {
    /// Rule family: `files`, `locks`, `red`, `presign`.
    pub regla: String,
    /// One line per finding, same text the Python rule emitted.
    pub detalle: Vec<String>,
}

impl Hallazgo {
    /// A single finding with one detail line.
    pub fn uno(regla: &str, detalle: String) -> Self {
        Self {
            regla: regla.to_string(),
            detalle: vec![detalle],
        }
    }
}

/// Errors: bad payloads or unreadable rule inputs. Git and clock failures
/// surface at the caller, never here.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The `frontera.txt` debt text does not parse.
    #[error("deuda no reconocida: {0}")]
    Deuda(String),
    /// A ticket field is missing or malformed.
    #[error("ticket no parseable: {0}")]
    Ticket(String),
    /// Listing the tree failed (git fell back to the walk, or both failed).
    #[error("nucleo ilegible: {0}")]
    Nucleo(String),
}
