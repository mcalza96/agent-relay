//! A request worktree's identity card (the marker a launch writes in its
//! gitdir) and the retirement of its remote branch once main holds it.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use relay_git::{Git, GitCli};
use serde_json::Value;

const MAIN: &str = "refs/remotes/origin/main";
/// The identity card a launch writes in the worktree's gitdir.
pub const MARKER: &str = "scrum-dev.json";

/// The worktree's gitdir, from its `.git` pointer file.
pub fn gitdir(directory: &Path) -> Option<PathBuf> {
    let texto = std::fs::read_to_string(directory.join(".git")).ok()?;
    let sufijo = texto.trim().strip_prefix("gitdir: ")?;
    relay_core::fs::canonical(&directory.join(sufijo)).ok()
}

/// The cycle's marker of a worktree, only when it names this directory.
pub fn metadata(directory: &Path) -> Result<Option<Value>, String> {
    let Some(marker) = gitdir(directory).map(|g| g.join(MARKER)) else {
        return Ok(None);
    };
    let Ok(texto) = std::fs::read_to_string(&marker) else {
        return Ok(None);
    };
    let datos: Value = serde_json::from_str(&texto).map_err(|e| e.to_string())?;
    // Both sides through the platform's one canonical form: the launcher
    // writes the path as built, and `std::fs::canonicalize` adds `\\?\` on
    // Windows, so a text comparison refused every worktree there.
    let propio = relay_core::fs::canonical(directory).ok();
    let suyo = datos
        .get("directory")
        .and_then(Value::as_str)
        .and_then(|d| relay_core::fs::canonical(Path::new(d)).ok());
    if !datos.is_object() || propio.is_none() || propio != suyo {
        return Err("metadata de worktree inconsistente".to_string());
    }
    Ok(Some(datos))
}

/// Why a remote branch was kept: its tip has commits outside `origin/main`.
pub const FUERA_DE_MAIN: &str = "rama remota con commits fuera de origin/main: no se borra";

/// Deletes `origin/<branch>` only when its tip is contained in `origin/main`.
///
/// `Ok(None)`: deleted, or there was nothing to delete. `Ok(Some(reason))`:
/// kept on purpose. `Err`: the push failed for another reason.
pub fn borrar_rama_remota(project: &str, rama: &str) -> Result<Option<String>, String> {
    let repo = Path::new(project);
    let git = GitCli;
    let referencia = format!("refs/remotes/origin/{rama}");
    let Ok(remota) = git.correr(repo, &["rev-parse", "--verify", &referencia]) else {
        return Ok(None);
    };
    let integrada = git.correr(repo, &["rev-parse", MAIN]).is_ok_and(|main| {
        relay_git::ancestro(&git, repo, remota.trim(), main.trim()).unwrap_or(false)
    });
    if !integrada {
        return Ok(Some(FUERA_DE_MAIN.to_string()));
    }
    if let Err(e) = git.correr(repo, &["push", "origin", "--delete", rama]) {
        let texto = e.to_string();
        if !texto.contains("does not exist") && !texto.to_lowercase().contains("not found") {
            return Err(texto);
        }
    }
    let _ = git.correr(repo, &["fetch", "origin", "--prune", "--quiet"]);
    Ok(None)
}
