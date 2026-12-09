//! STATUS.md, foco y archivo como vistas del log (epic-rust, `MODULOS.md` §2.5).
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
