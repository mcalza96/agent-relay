//! Worktree removal. Every `git` run goes through the injected [`Git`]
//! seam (same as [`crate::arbol`]).

use std::path::{Path, PathBuf};

use crate::{Error, Git};

/// Whether git holds a lock on this worktree.
fn locked(git: &dyn Git, repo: &Path, path: &Path) -> Result<bool, Error> {
    let out = git.correr(repo, &["worktree", "list", "--porcelain"])?;
    let target = real(path);
    let mut found = false;
    let mut is_locked = false;
    for line in out.lines() {
        if let Some(rest) = line.strip_prefix("worktree ") {
            found = real(Path::new(rest)) == target;
            is_locked = false;
        } else if found && line.starts_with("locked") {
            is_locked = true;
        } else if found && line.is_empty() {
            break;
        }
    }
    Ok(is_locked)
}

/// Unlock (best-effort, only when locked) and force-remove the worktree.
/// Takes the trait object so injected-seam callers (`&dyn Git`) reuse this
/// one retirement instead of re-implementing unlock+remove.
pub fn remove(git: &dyn Git, repo: &Path, path: &Path) -> Result<(), Error> {
    if locked(git, repo, path).unwrap_or(false) {
        git.correr(repo, &["worktree", "unlock", &path.to_string_lossy()])?;
    }
    git.correr(
        repo,
        &["worktree", "remove", "--force", &path.to_string_lossy()],
    )?;
    Ok(())
}

/// Best-effort canonical path: falls back to the input when it does not exist.
fn real(path: &Path) -> PathBuf {
    relay_core::fs::canonical(path).unwrap_or_else(|_| path.to_path_buf())
}
