//! Compiled build-dir seeds for new dev worktrees (TARGET-CLONADO).
//!
//! A fresh dev worktree compiles from scratch in its own `build_dirs`.
//! Seeding copies an already-compiled main tree into the new
//! worktree before the dev starts (copy-on-write where the platform has
//! it, a plain copy on Windows), so only changed crates rebuild. One
//! worktree, one seed; the seed is never written by a dev.
//!
//! The seed adds no builds: it is either a warm gate slot (a main tree the
//! gate already compiled, read under the slot flock so the gate fails over
//! instead of rewriting it mid-clone) or the main checkout itself, but
//! only while nobody builds in it. Without a seed, without any copy,
//! or when the project opts out, the launch proceeds unseeded (fail-open,
//! one launcher log line).

use std::path::{Path, PathBuf};

/// Copy-on-write clones every declared `build_dirs` entry from a compiled
/// main tree into `worktree`, before the dev starts.
///
/// Returns `None` when the worktree is seeded (or there is nothing to
/// seed); otherwise the one-line reason the launch proceeds unseeded.
pub fn seed_build_dirs(project: &Path, worktree: &Path) -> Option<String> {
    let config = match relay_config::leer(project) {
        Ok(config) => config,
        Err(e) => return Some(format!("unreadable proyecto.toml: {e}")),
    };
    let resources = config.resources.as_ref();
    let dirs: &[String] = resources.map_or(&[], |r| r.build_dirs.as_slice());
    if dirs.is_empty() {
        return None;
    }
    if !resources.is_some_and(|r| r.seed_enabled()) {
        return None;
    }
    let wanted: Vec<&str> = dirs
        .iter()
        .filter(|d| crate::recursos::is_relative_build_dir(d))
        .map(String::as_str)
        .collect();
    if wanted.is_empty() {
        return None;
    }
    if let Some(slot) = relay_gate::tree::locked_seed_slot(project) {
        let holds = wanted.iter().any(|d| slot.path.join(d).is_dir());
        if holds {
            let root = slot.path.clone();
            return clone_all(&root, worktree, &wanted, Some(slot));
        }
        // The slot holds none of the wanted dirs: release it and try the
        // checkout below (the guard drops here).
    }
    match quiescent_seed(project, &wanted) {
        Some(root) => clone_all(&root, worktree, &wanted, None),
        None => Some(
            "no compiled seed: no warm slot holds the build dirs and the main checkout is busy or unbuilt"
                .to_string(),
        ),
    }
}

/// The main checkout as seed, but only while nobody builds in it: no live
/// process under the project means nothing writes the seed while it
/// clones. A torn clone stays safe (cargo rebuilds on fingerprint
/// mismatch), it just seeds nothing that round.
fn quiescent_seed(project: &Path, wanted: &[&str]) -> Option<PathBuf> {
    if !wanted.iter().any(|d| project.join(d).is_dir()) {
        return None;
    }
    if crate::recursos::live_pids_under(project).is_empty() {
        Some(project.to_path_buf())
    } else {
        None
    }
}

/// Clones every `wanted` dir present in `seed` into `worktree`, skipping
/// the ones the worktree already has. `_guard` holds the slot flock for
/// the whole clone. The first failure stops the seed (fail-open): earlier
/// dirs stay as cheap clones, later ones simply build from scratch.
fn clone_all(
    seed: &Path,
    worktree: &Path,
    wanted: &[&str],
    _guard: Option<relay_gate::tree::SeedSlot>,
) -> Option<String> {
    for dir in wanted {
        let (src, dst) = (seed.join(dir), worktree.join(dir));
        if !src.is_dir() || dst.exists() {
            continue;
        }
        match relay_core::fs::clone_dir_cow(&src, &dst) {
            Ok(relay_core::fs::CowClone::Cloned) => {}
            Ok(relay_core::fs::CowClone::Unsupported(reason)) => {
                return Some(format!("copy-on-write unavailable: {reason}"));
            }
            Err(e) => {
                return Some(format!("seed clone of {dir} failed: {e}"));
            }
        }
    }
    None
}
