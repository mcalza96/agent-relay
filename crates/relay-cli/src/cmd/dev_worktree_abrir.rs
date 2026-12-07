//! `relay dev_worktree linea abrir <root> --linea N --pm PM --repo R` (RUST-66 tramo 3e):
//! binds the project, fetches a fresh `origin/main`, opens the line in relay-request and
//! seeds a new worktree with the project's `[estado]`. Same argv as the Python CLI it replaces.

use relay_git::arbol::{Git, GitCli};
use serde_json::Value;
use std::path::Path;

/// The command a PM without a registered session runs (quoted in the refusal).
fn alta(root: &Path, pm: &str, project: &Path) -> String {
    let relay = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "relay".to_string());
    [
        relay.as_str(),
        "wake",
        "--pm",
        &root.display().to_string(),
        pm,
        "--repo",
        &project.display().to_string(),
    ]
    .iter()
    .map(|a| relay_gate::runner::citar(a))
    .collect::<Vec<_>>()
    .join(" ")
}

/// Opens `nombre` for `pm` on `repo`; returns the line record.
pub fn abrir(
    root: &Path,
    nombre: &str,
    pm: &str,
    repo: &str,
    git: &dyn Git,
) -> Result<Value, String> {
    let project = relay_engine::lanzamiento::vinculo(root, Path::new(repo), git)?;
    // GATE-FUERA-CANDADO: the fetch runs before the launch lock is taken.
    git.correr(&project, &["fetch", "origin", "main"])
        .map_err(|e| e.to_string())?;
    let base = git
        .correr(&project, &["rev-parse", "origin/main"])
        .map_err(|e| e.to_string())?;
    let hecho = relay_request::lineas_abrir::abrir(
        root,
        nombre,
        pm,
        &project.display().to_string(),
        base.trim(),
        &alta(root, pm, &project),
    )?;
    let linea = hecho.get("linea").cloned().unwrap_or(Value::Null);
    if hecho.get("nueva").and_then(Value::as_bool) == Some(true) {
        if let Some(dir) = linea.get("directory").and_then(Value::as_str) {
            let config = relay_config::proyecto::leer(&project).map_err(|e| e.to_string())?;
            let state = relay_gate::tree::State::from_config(config.estado.as_ref())
                .map_err(|e| e.to_string())?;
            relay_gate::tree::clone_state(&project, Path::new(dir), &state);
        }
    }
    Ok(linea)
}

/// CLI entry: `--linea`, `--pm` and `--repo` are required.
pub fn run(
    root: &Path,
    linea: Option<&str>,
    pm: Option<&str>,
    repo: Option<&str>,
) -> Result<Value, String> {
    match (linea, pm, repo) {
        (Some(l), Some(p), Some(r)) => abrir(root, l, p, r, &GitCli),
        _ => Err("linea abrir requiere --pm y --repo".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_requires_pm_and_repo() {
        let root = Path::new("/g/inbox");
        for (pm, repo) in [(None, Some("/r")), (Some("PM-x"), None)] {
            assert_eq!(
                run(root, Some("l"), pm, repo).unwrap_err(),
                "linea abrir requiere --pm y --repo"
            );
        }
    }

    #[test]
    fn the_registration_command_is_shell_quoted() {
        let texto = alta(Path::new("/g/in box"), "PM-x", Path::new("/r"));
        assert!(
            texto.ends_with(" wake --pm '/g/in box' PM-x --repo /r"),
            "{texto}"
        );
    }
}
