//! Process rules over a parsed [`Ticket`] (epic-rust, RUST-43).
//!
//! Pure rule half of `scripts/worktree/prefirma.py`, `scripts/worktree/pr_boundary.py`
//! (neto half), `scripts/gate/runner.py` (`_candados_borrados` decision,
//! `_rojo_sin_fix` pre-execution routing) and `scripts/gate/boundary.py`
//! (`archivos_nucleo`). Git, clocks and thresholds stay
//! caller-side (the Python bridge gathers, like `relay-gate::candados`):
//! every function here is pure over the inputs it receives.
//!
//! The only parser is [`Ticket::parsear`]: ticket fields scattered over
//! regexes (`_es_epic_rust`, `_clase_bug`) become one typed value.
#![forbid(unsafe_code)]

pub mod capacidades;
pub mod diff;
pub mod files;
pub mod locks;
pub mod presign;
pub(crate) mod pylit;
pub mod red;
pub mod scan;
pub mod stmts;
pub mod ticket;
pub mod token;
pub mod trailer;

/// Errors: bad payloads or unreadable rule inputs. Git and clock failures
/// surface at the caller, never here.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A ticket field is missing or malformed.
    #[error("ticket no parseable: {0}")]
    Ticket(String),
}
