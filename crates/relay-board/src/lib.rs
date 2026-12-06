//! STATUS.md, foco y archivo como vistas del log (epic-rust, `MODULOS.md` §2.5).
//!
//! RUST-70: `status` (single-row edits, derived states, record brake) and
//! `pendientes` (read-only projection) are the pure halves of
//! `scripts/board/status.py` and `scripts/board/pending.py`. The Python
//! bridges gather files, receipts and git facts; every decision lives here.
#![forbid(unsafe_code)]

pub mod archivo;
pub mod pendientes;
pub mod reunir;
pub mod status;
