//! Process rules (epic-rust, RUST-43).
//!
//! Pure rule half of `scripts/worktree/prefirma.py`, `scripts/worktree/pr_boundary.py`
//! (neto half), `scripts/gate/runner.py` (`_candados_borrados` decision,
//! `_rojo_sin_fix` pre-execution routing) and `scripts/gate/boundary.py`
//! (`archivos_nucleo`). Git, clocks and thresholds stay
//! caller-side (the Python bridge gathers, like `relay-gate::candados`):
//! every function here is pure over the inputs it receives.
#![forbid(unsafe_code)]

pub mod capacidades;
pub mod diff;
pub mod files;
pub mod locks;
pub mod presign;
pub mod red;
pub mod scan;
pub mod ticket;
pub mod trailer;
