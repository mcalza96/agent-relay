//! Stale worktree sweep: lists worktrees left by finished requests, reaps
//! stale ones with `--reap`. Decisions reuse [`relay_git::worktree`];
//! execution reuses `dev_worktree` actions; terminal-order check reuses
//! `vida_lecturas::atender_estado` (fail-keep fallback).

#[path = "stale_worktrees/barrido.rs"]
pub mod barrido;
#[path = "stale_worktrees/cierre.rs"]
pub mod cierre;
#[path = "stale_worktrees/lista.rs"]
pub mod lista;
#[path = "stale_worktrees/ordenes.rs"]
pub mod ordenes;
#[path = "stale_worktrees/postgres.rs"]
pub mod postgres;

pub(crate) const REMOTE: &str = "origin/main";
pub(crate) const BASE: &str = "main";
/// Default `--older-than` hours, reused by the wake pass.
pub(crate) const OLDER_HOURS: f64 = 24.0;

pub use lista::run;

pub(crate) use ordenes::{launch_records, order_alive, receipts};
