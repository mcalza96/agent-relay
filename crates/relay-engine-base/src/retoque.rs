//! Mechanical retouch of a request's worktree (PM-MECHANICAL-BY-CODE 3,
//! ROJO-MERGE-A-DEV): the engine invokes it on a merge red whose red phases
//! are all declared under `[retoque] fases`.
//!
//! Runs `[retoque] comandos` with `sh -c` in the verified worktree, commits
//! the tracked fixes with the `Retoque: <pedido>` trailer, and delivers the
//! new head again. Refuses naming `[retoque]` when the project does not
//! declare it. Language-agnostic: no language is named here; the project
//! declares its own commands and mechanical phases.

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
fn tracked_paths(git: &dyn Git, dir: &Path) -> Result<Vec<String>, String> {
    let estado = git
        .correr(dir, &["status", "--porcelain", ":!target/"])
        .map_err(|e| e.to_string())?;
    Ok(estado
        .lines()
        .filter(|l| !l.starts_with("??"))
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect())
}

fn exigir_sin_modificados(git: &dyn Git, dir: &Path) -> Result<(), String> {
    let tocados = tracked_paths(git, dir)?;
    if tocados.is_empty() {
        return Ok(());
    }
    Err(format!(
        "el worktree tiene cambios sin commit: {}",
        tocados.join(", ")
    ))
}

/// Declared `[retoque] comandos` of the project, `None` without the section.
pub fn read_commands(project: &Path) -> Result<Option<Vec<String>>, String> {
    let config = relay_config::proyecto::leer(project).map_err(|e| e.to_string())?;
    Ok(config.retoque.map(|r| r.comandos))
}

/// Declared `[retoque] fases` of the project: the gate phases the commands
/// heal. Empty without the section, so nothing is ever called mechanical.
pub fn read_phases(project: &Path) -> Result<Vec<String>, String> {
    let config = relay_config::proyecto::leer(project).map_err(|e| e.to_string())?;
    Ok(config.retoque.map_or_else(Vec::new, |r| r.fases))
}

/// Runs shell commands with `sh -c` in `dir`, stopping at the first red one.
pub fn run_commands(dir: &Path, commands: &[String]) -> Result<(), String> {
    let shell = relay_core::proceso::shell()?;
    for comando in commands {
        let salida = std::process::Command::new(&shell)
            .arg("-c")
            .arg(comando)
            .current_dir(dir)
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
    Ok(())
}

/// Tracked modifications after healing, for the delivery refusal.
pub fn tracked_modified(git: &dyn Git, dir: &Path) -> Result<Vec<String>, String> {
    tracked_paths(git, dir)
}

/// Runs `[retoque] comandos` in the dev worktree before the gate.
///
/// Without the section (or with an unreadable config) it changes nothing and
/// reports `false`, so `entregar` behaves as today. With the section it runs
/// the same commands `retocar` runs; when they touch tracked files it refuses
/// with the exact commit command, so the dev commits the mechanical fix and
/// delivers a healed head instead of sending mechanical red to the gate.
pub fn heal_for_delivery(git: &dyn Git, project: &Path, dir: &Path) -> Result<bool, String> {
    let Some(commands) = read_commands(project).unwrap_or(None) else {
        return Ok(false);
    };
    run_commands(dir, &commands)?;
    let touched = tracked_modified(git, dir)?;
    if touched.is_empty() {
        return Ok(true);
    }
    Err(format!(
        "cambios mecánicos sin commit en {}: {}; commitea con: git -C {} add -u && git -C {} commit",
        dir.display(),
        touched.join(", "),
        dir.display(),
        dir.display()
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
    let comandos = read_commands(&project)?.ok_or_else(|| {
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
    run_commands(&dir, &comandos)?;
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
/// passes `relay_core::entorno::exe_actual()`. Returns the delivery exit code.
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
