//! `relay dev_worktree retocar`: the PM's mechanical fix-up in the request's
//! worktree (PM-MECHANICAL-BY-CODE 3).
//!
//! Runs `[retoque] comandos` with `sh -c` in the verified worktree, commits
//! the tracked fixes with the `Retoque: <pedido>` trailer, and the CLI
//! delivers the new head again. Refuses naming `[retoque]` when the project
//! does not declare it. Language-agnostic: no language is named here; the
//! project declares its own commands and mechanical phases.

#![forbid(unsafe_code)]

use crate::lanzamiento::entrada;
use relay_git::arbol::Git;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Trailer attributing the fix-up commit to the request.
#[must_use]
pub fn trailer(id: &str) -> String {
    format!("Retoque: {id}")
}

/// Last 5 lines of a failed command: enough to name the cause, never the log.
fn cola(salida: &str) -> String {
    salida
        .lines()
        .rev()
        .take(5)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<Vec<_>>()
        .join("\n")
}

/// Tracked modifications in `dir`: untracked tool droppings (`.cargo/`, …)
/// never join the fix-up commit, and `target/` never counts.
fn exigir_sin_modificados(git: &dyn Git, dir: &Path) -> Result<(), String> {
    let estado = git
        .correr(dir, &["status", "--porcelain", ":!target/"])
        .map_err(|e| e.to_string())?;
    let tocados: Vec<&str> = estado
        .lines()
        .filter(|l| !l.starts_with("??"))
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if tocados.is_empty() {
        return Ok(());
    }
    Err(format!(
        "el worktree tiene cambios sin commit: {}",
        tocados.join(", ")
    ))
}

/// Runs the `[retoque] comandos` of the project in the request's worktree and
/// commits the tracked fixes with the `Retoque: <pedido>` trailer.
///
/// Returns `{"id", "commit" (new head), "committed"}`. Without changes the
/// head is delivered as is; the caller delivers it again.
pub fn aplicar(root: &Path, id: &str, git: &dyn Git) -> Result<Value, String> {
    let entry = entrada(root, id, git)?;
    let project = PathBuf::from(
        entry
            .get("project")
            .and_then(Value::as_str)
            .unwrap_or_default(),
    );
    let config = relay_config::proyecto::leer(&project).map_err(|e| e.to_string())?;
    let retoque = config.retoque.as_ref().ok_or_else(|| {
        "el proyecto no declara [retoque] en .agent-relay/proyecto.toml: sin sección no hay comandos que correr".to_string()
    })?;
    let dir = PathBuf::from(
        entry
            .get("directory")
            .and_then(Value::as_str)
            .unwrap_or_default(),
    );
    if !dir.is_dir() {
        return Err("el pedido no tiene worktree administrado".to_string());
    }
    exigir_sin_modificados(git, &dir)?;
    for comando in &retoque.comandos {
        let salida = std::process::Command::new("sh")
            .arg("-c")
            .arg(comando)
            .current_dir(&dir)
            .output()
            .map_err(|e| format!("no se pudo correr {comando:?} en {}: {e}", dir.display()))?;
        if !salida.status.success() {
            let texto = String::from_utf8_lossy(&salida.stderr);
            let texto = if texto.trim().is_empty() {
                String::from_utf8_lossy(&salida.stdout)
            } else {
                texto
            };
            return Err(format!(
                "el retoque falló en {comando:?} (rc {}): {}",
                salida.status.code().unwrap_or(-1),
                cola(&texto)
            ));
        }
    }
    git.correr(&dir, &["add", "-u"])
        .map_err(|e| e.to_string())?;
    // `diff --cached --quiet` fails exactly when something is staged.
    let committed = git.correr(&dir, &["diff", "--cached", "--quiet"]).is_err();
    if committed {
        let mensaje = format!("Retoque mecánico\n\n{}", trailer(id));
        git.correr(&dir, &["commit", "-m", &mensaje])
            .map_err(|e| e.to_string())?;
    }
    let head = git
        .correr(&dir, &["rev-parse", "HEAD"])
        .map_err(|e| e.to_string())?;
    Ok(
        json!({"id": id, "commit": head, "committed": committed, "retoque": id,
              "directory": dir.display().to_string()}),
    )
}

/// Delivers the retouched head again through the request's own command:
/// `relay dev_worktree entregar <root> --pedido <id> --commit <head>`,
/// run with the worktree as cwd. `exe` is the current binary; the caller
/// passes `std::env::current_exe`. Returns the delivery exit code.
pub fn entregar_con(exe: &Path, root: &Path, id: &str, head: &str, dir: &Path) -> i32 {
    match std::process::Command::new(exe)
        .args([
            "dev_worktree",
            "entregar",
            &root.display().to_string(),
            "--pedido",
            id,
            "--commit",
            head,
        ])
        .current_dir(dir)
        .status()
    {
        Ok(estado) => estado.code().unwrap_or(1),
        Err(e) => {
            eprintln!("retocar: no se pudo entregar de nuevo ({e})");
            1
        }
    }
}
