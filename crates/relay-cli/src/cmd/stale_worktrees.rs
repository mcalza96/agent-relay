//! Stale worktree sweep (native `stale_worktrees`, PY-CUT-SWEEP-R2).
//!
//! Ports `scripts/sweep/stale_worktrees.py` whole: listing every worktree
//! left behind by a finished request, and reaping the stale ones with
//! `--reap`. Decisions reuse [`relay_git::worktree`] (`classify`,
//! `Verdict::decide`, `conserve`, `remove`, `prune`); execution reuses the
//! native `dev_worktree` actions (`cerrar`, `descartar`, `retirar_dir`).
//! The terminal-order check reuses the native order-life reader
//! (`vida_lecturas::atender_estado`) with a fail-keep session fallback.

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

/// Short ref the sweep compares against (`core/main.py REMOTO`).
pub(crate) const REMOTE: &str = "origin/main";
/// Default `--base` (`core/main.py NOMBRE`).
pub(crate) const BASE: &str = "main";
/// Default `--older-than` hours, reused by the wake pass.
pub(crate) const OLDER_HOURS: f64 = 24.0;

pub use lista::run;

pub(crate) use ordenes::{gestion_of, launch_records, order_alive, receipts};
