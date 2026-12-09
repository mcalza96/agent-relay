//! STATUS.md, foco y archivo como vistas del registro (epic-rust, `MODULOS.md` §2.5).
//!
//! Native port of `scripts/board/status.py`, `pending.py`, `brake_state.py`,
//! `archive.py`, `focus.py` and `focus_mantener.py` (RUST-70-STATUS, absorbs
//! RUST-71-FOCO): the board reads and edits STATUS rows, derives the written
//! states from the receipts (reusing the RUST-67 derivation in
//! `relay-engine`), projects the pending work and archives what is done.
//! No `std::env`, no wall clock in here: callers pass paths, stamps and
//! ports in (`relay-core::entorno` owns the clock).
#![forbid(unsafe_code)]

/// Ancla de foco para `relay ancla` (RUST-ANCLA): composición nativa del
/// ancla de proyecto/línea/PM más la resolución de sus rutas.
pub mod ancla;
/// Lint por archivo del foco para las banderas `[ancla]` (RUST-ANCLA).
pub mod ancla_check;
/// Mapa de líneas del PO para el ancla (RUST-ANCLA).
pub mod ancla_mapa;
/// Resolución de rutas y config del foco (RUST-ANCLA).
pub mod ancla_ruta;
pub mod archivar;
pub mod derivar;
pub mod escribir;
pub mod filas;
pub mod foco_mantener;
pub mod focus;
pub mod freno;
/// Identidad de roles y topes para gate (RUST-93B4): lo que
/// `scripts/gate/` leía de `core.roles` / `core.thresholds`.
pub mod identidad;
pub mod mando;
pub mod partes;
pub mod pendientes;
pub mod reunir;
