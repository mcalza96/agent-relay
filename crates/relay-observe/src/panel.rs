//! Incremental panel: text views plus the event cursor.
//!
//! Gathering stays in Python until RUST-81 ports the pulse; this module
//! owns the pure text and the cursor that makes refreshes cost only new
//! events. Layout: `format` (numbers, levels), `cells` (shared table
//! cells), `single` (single-project blocks), `running` (stuck and open),
//! `frame` (cycle, footer, layout), `machine` (machine paragraph and
//! projects), `machine_table` (global machine table), `roles` (compact
//! roles), `views` (machine/global entry points), `tabs` (tab strip and
//! state), `cursor` (per-source offsets over append-only logs).
#![forbid(unsafe_code)]

pub mod cells;
pub mod cursor;
pub mod format;
pub mod frame;
pub mod machine;
pub mod machine_table;
pub mod roles;
pub mod running;
pub mod single;
pub mod summary;
pub mod tabs;
pub mod views;

pub use cursor::{Cursor, RefreshCost};
pub use tabs::TabState;
