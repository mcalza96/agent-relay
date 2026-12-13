//! Ancestry primitives (CONS-PRIMITIVAS): the single
//! `merge-base --is-ancestor` definitions every crate used to copy, plus
//! the two semantic variants callers actually differed on.

use std::path::Path;
use std::process::Command;

use crate::arbol::Git;
use crate::Error;

/// The remote main ref every `en_main` read resolves against.
pub const MAIN_REF: &str = "refs/remotes/origin/main";

/// `merge-base --is-ancestor a b`: `Ok(false)` on rc 1 (git says nothing,
/// empty detail), `Err` on any other failure.
pub fn ancestro(git: &dyn Git, repo: &Path, a: &str, b: &str) -> Result<bool, Error> {
    match git.correr(repo, &["merge-base", "--is-ancestor", a, b]) {
        Ok(_) => Ok(true),
        Err(Error::Git { detalle, .. }) if detalle.is_empty() => Ok(false),
        Err(e) => Err(e),
    }
}

/// `commit` is in `origin/main`; anything git cannot answer is "no".
#[must_use]
pub fn en_main(git: &dyn Git, repo: &Path, commit: &str) -> bool {
    git.correr(repo, &["rev-parse", MAIN_REF])
        .ok()
        .is_some_and(|main| ancestro(git, repo, commit, main.trim()).unwrap_or(false))
}

/// Direct parents of `commit`, in git's order (empty for a root); a git
/// failure is `None`, never a partial answer.
#[must_use]
pub fn padres(git: &dyn Git, repo: &Path, commit: &str) -> Option<Vec<String>> {
    let salida = git
        .correr(repo, &["rev-list", "--parents", "-n", "1", commit])
        .ok()?;
    let mut tokens = salida.split_whitespace();
    // The first token is the commit itself; the rest are its parents.
    tokens.next()?;
    Some(tokens.map(str::to_string).collect())
}

/// [`ancestro`] variant that verifies both commits exist before answering
/// "no": an unknown commit is an error, not a plain `false`.
pub fn ancestro_verified(
    git: &dyn Git,
    repo: &Path,
    older: &str,
    newer: &str,
) -> Result<bool, String> {
    if matches!(ancestro(git, repo, older, newer), Ok(true)) {
        return Ok(true);
    }
    for c in [older, newer] {
        git.correr(repo, &["cat-file", "-e", &format!("{c}^{{commit}}")])
            .map_err(|_| "no se pudo comprobar la ascendencia".to_string())?;
    }
    Ok(false)
}

/// [`ancestro`] variant over the real CLI with the exit-code split callers
/// relied on: rc 0 yes, rc 1 no, anything else fails with git's stderr.
pub fn ancestro_cli(repo: &Path, a: &str, b: &str) -> Result<bool, String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["merge-base", "--is-ancestor", a, b])
        .envs(relay_core::entorno::SESSION_NO_EDITOR)
        .output()
        .map_err(|e| e.to_string())?;
    match out.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(String::from_utf8_lossy(&out.stderr).trim().to_string()),
    }
}
