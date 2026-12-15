//! Global panel view: text over the photo plus the event cursor.
//!
//! Gathering stays in Python until RUST-81 ports the pulse; this module
//! owns the pure text of the single global view and the cursor that makes
//! refreshes cost only new events. Layout: `format` (numbers, levels),
//! `machine` (project rows), `machine_table` (global machine table),
//! `roles` (compact roles), `views` (global entry point), `cursor`
//! (per-source offsets over append-only logs).
#![forbid(unsafe_code)]

pub mod cursor;
pub mod format;
pub mod machine;
pub mod machine_table;
pub mod prs;
pub mod roles;
pub mod summary;
pub mod views;

pub use cursor::{Cursor, RefreshCost};
