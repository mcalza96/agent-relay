//! Evidence-block checker for agent reports (RUST-84A-1).
//!
//! Native port of `scripts/observe/check_report.py`: it lists the `$ command`
//! blocks of a report, flags signs of hand editing (an ellipsis inside a
//! block, output with no `$ command` line) and, through an injected runner,
//! re-runs each command and compares its output with the pasted one.
//!
//! Parsing, flagging and comparing are pure; the only effect is the runner's.
//! `--mask` patterns use a small documented subset of Python `re` (literals,
//! `.`, `[...]` classes, `*+?`, `^$`, `\d\w\s` escapes). Groups, the
//! alternation character and an unsupported construct parse as literal
//! characters instead of failing. This is an intentional difference: the
//! workspace pins its dependencies in `Cargo.toml` (RUST-00) and no regex
//! crate is available to this ticket.
#![forbid(unsafe_code)]

pub mod blocks;
pub mod diff;
pub mod mask;
pub mod run;

pub use blocks::{parse, static_flags};
pub use diff::unified_diff;
pub use mask::{normalize, Mask};
pub use run::run_report;

/// One `$ command` line with the output pasted after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    /// 1-based line of the `$ ` line in the report.
    pub line: usize,
    /// Command text (`\n`-joined when continued with a trailing `\`).
    pub cmd: String,
    /// Pasted output lines after the `$ ` line.
    pub expected: Vec<String>,
}

/// One fenced block with the commands found inside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    /// 1-based line of the opening fence.
    pub start: usize,
    /// `(line number, text)` inside the fences.
    pub lines: Vec<(usize, String)>,
    /// Commands found inside the block.
    pub commands: Vec<Command>,
}

/// Why a re-run produced no comparable output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunFail {
    Timeout,
}

/// Runs one evidence command; process handling lives with the caller.
pub trait Runner {
    fn run(&self, cmd: &str, cwd: Option<&str>, timeout_secs: u64) -> Result<Vec<String>, RunFail>;
}

/// Options of one report check; mirrors the Python flags.
#[derive(Debug, Clone, Default)]
pub struct Options {
    pub run: bool,
    pub only: Vec<usize>,
    pub cwd: Option<String>,
    pub timeout_secs: u64,
    pub masks: Vec<Mask>,
}
