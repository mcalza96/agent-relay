//! Fast-forward of the main checkout for `skill_al_dia --forzar`.
//!
//! After a manual merge the shared checkout may sit behind `origin/main`
//! with a broken config; `--forzar` brings it to `origin/main` with
//! `git merge --ff-only` only. A dirty checkout, another branch or a
//! diverged history refuses with a notice and leaves the checkout alone:
//! only a clean fast-forward ever moves it.

use relay_git::arbol::Git;
use serde_json::{json, Value};
use std::path::Path;

/// Remote ref the main checkout follows.
pub const REMOTE_REF: &str = "refs/remotes/origin/main";

/// Branch the main checkout is expected to sit on.
pub const EXPECTED_BRANCH: &str = "main";

/// Outcome of [`advance`]: the new head, or the reason it stayed put.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Already at `origin/main`; nothing moved.
    Current,
    /// Fast-forwarded to `origin/main`; carries the new head.
    Advanced(String),
}

/// Fast-forward `project` to `origin/main` (`git merge --ff-only`).
///
/// Fetches first, then advances only when the checkout sits on `main`,
/// has no tracked changes and is strictly behind. Anything else is an
/// `Err` notice and the checkout is left alone: a dirty tree, another
/// branch, a diverged history or a failed fetch never moves it.
///
/// # Errors
/// The Spanish notice the caller prints when the checkout stays put.
pub fn advance(git: &dyn Git, project: &Path) -> Result<Outcome, String> {
    git.correr(project, &["fetch", "origin", "main"])
        .map_err(|e| {
            format!(
                "checkout principal sin sincronizar: fetch de origin/main falló ({})",
                detalle(&e)
            )
        })?;
    let remote = git
        .correr(project, &["rev-parse", REMOTE_REF])
        .map_err(|e| e.to_string())?;
    let remote = remote.trim();
    let head = git
        .correr(project, &["rev-parse", "HEAD"])
        .map_err(|e| e.to_string())?;
    let head = head.trim();
    if head == remote {
        return Ok(Outcome::Current);
    }
    let branch = git
        .correr(project, &["rev-parse", "--abbrev-ref", "HEAD"])
        .map_err(|e| e.to_string())?;
    if branch.trim() != EXPECTED_BRANCH {
        return Err(format!(
            "checkout principal en otra rama ({}): --forzar solo avanza main con origin/main",
            branch.trim()
        ));
    }
    let dirty = git
        .correr(project, &["status", "--porcelain", "--untracked-files=no"])
        .map_err(|e| e.to_string())?;
    if !dirty.trim().is_empty() {
        return Err(format!(
            "checkout principal con cambios sin commit ({}): --forzar no los toca",
            project.display()
        ));
    }
    git.correr(project, &["merge", "--ff-only", remote])
        .map_err(|e| {
            format!(
                "checkout principal sin avanzar a {}: {}",
                head12(remote),
                detalle(&e)
            )
        })?;
    Ok(Outcome::Advanced(remote.to_string()))
}

/// First line of a git failure, never empty.
fn detalle(e: &relay_git::Error) -> String {
    let first = e
        .to_string()
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    if first.is_empty() {
        "falló".to_string()
    } else {
        first
    }
}

/// Twelve-char short sha for notices.
fn head12(sha: &str) -> String {
    sha.get(..12).unwrap_or(sha).to_string()
}

/// Serves one `skill.checkout_avanzar` bridge call.
///
/// `{"project": "/checkout"}` runs the fast-forward with the real CLI and
/// answers `{"advance": <sha|null>, "notice": <msg|null>}`: expected
/// refusals (dirty, diverged, another branch, offline) arrive as a notice,
/// never as a bridge error. `Err` is a usage error for the caller log.
pub fn attend(payload: &Value) -> Result<Value, String> {
    let project = payload
        .get("project")
        .and_then(Value::as_str)
        .filter(|p| !p.trim().is_empty())
        .ok_or_else(|| "skill.checkout_avanzar: la carga trae {\"project\": …}".to_string())?;
    match advance(&relay_git::arbol::GitCli, Path::new(project)) {
        Ok(Outcome::Current) => Ok(json!({"advance": Value::Null, "notice": Value::Null})),
        Ok(Outcome::Advanced(head)) => Ok(json!({"advance": head, "notice": Value::Null})),
        Err(notice) => Ok(json!({"advance": Value::Null, "notice": notice})),
    }
}
