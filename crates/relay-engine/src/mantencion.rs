//! Machine sweep maintenance (RUST-53B): quota per project, ordered by attention.
//!
//! Ports the pure decisions of `scripts/sweep/machine_sweep.py`: how the
//! budget `P` is split across projects with pending work, who runs first
//! (oldest sweep mark, no starvation), and the sweep-mark plan. The child
//! spawning stays with the caller (the motor owns it since RUST-53A);
//! only the arithmetic moves here, so the binary and the tests share it.

use std::collections::HashMap;

/// Budget of one machine pass, in seconds (owner decision, 2026-11-24).
pub const BUDGET_SECS: f64 = 300.0;

/// Floor per project with work: nobody with work gets zero.
pub const MIN_QUOTA_SECS: f64 = 60.0;

/// `remaining / pending`, never below `minimum` (mirrors `cuota_para`).
#[must_use]
pub fn quota_for(remaining: f64, pending: usize, minimum: f64) -> f64 {
    if pending == 0 || remaining <= 0.0 {
        return 0.0;
    }
    (remaining / pending as f64).max(minimum)
}

/// Per-project quota: what one does not use flows to the next ones.
///
/// Order-preserving like `repartir`: `used[repo]` discounts the real spend
/// of the projects that already ran; without it each is assumed to exhaust
/// its quota.
#[must_use]
pub fn share(
    budget: f64,
    minimum: f64,
    repos: &[String],
    used: &HashMap<String, f64>,
) -> Vec<(String, f64)> {
    let mut remaining = budget;
    let mut out = Vec::with_capacity(repos.len());
    for (i, repo) in repos.iter().enumerate() {
        let quota = quota_for(remaining, repos.len() - i, minimum);
        out.push((repo.clone(), quota));
        remaining = (remaining - used.get(repo).copied().unwrap_or(quota)).max(0.0);
    }
    out
}

/// Oldest sweep mark first (ties by repo): no project starves.
///
/// `entries` is `(repo, mark_mtime)`; unreadable marks read as epoch, like
/// the Python fallback to `0.0`.
#[must_use]
pub fn order_by_attention(entries: &[(String, f64)]) -> Vec<String> {
    let mut sorted = entries.to_vec();
    sorted.sort_by(|a, b| {
        a.1.partial_cmp(&b.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.0.cmp(&b.0))
    });
    sorted.into_iter().map(|(repo, _)| repo).collect()
}

/// Sweep-mark plan: touch in reverse pass order with rising instants, so the
/// project that ran last carries the oldest mark and starts the next pass.
///
/// Pure plan over the pass order; the caller applies the mtimes.
#[must_use]
pub fn attention_marks(pass_order: &[String], now: f64) -> Vec<(String, f64)> {
    pass_order
        .iter()
        .rev()
        .enumerate()
        .map(|(i, repo)| (repo.clone(), now + i as f64))
        .collect()
}
