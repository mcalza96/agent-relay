//! Gate by tree: typed builders for the bounded red command.
//!
//! M-218 keeps a single module in this ticket: the `red_command` builder,
//! which replaces the deleted `scripts/gate/comando_rojo.py`. Everything else
//! the ticket lists (`verdict`, `book`, `gate_status`, `red`, `rerun`,
//! `ratchet`, JUnit parsing) stays in Python until the F4 ticket that moves
//! its live callers.
#![forbid(unsafe_code)]

pub mod red_command;
