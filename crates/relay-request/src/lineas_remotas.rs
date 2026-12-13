//! Remote branches of PM lines: delete `origin/<branch>` once its tip is in
//! `origin/main`, and prune every line record (`linea podar-remotas`).
//!
//! Port of `worktree.lines._borrar_rama_remota` and
//! `prune_closed_remote_branches` (RUST-66 tramo 3).

#![forbid(unsafe_code)]

use std::path::Path;

use relay_git::{Git, GitCli};
use serde_json::Value;

const MAIN: &str = "refs/remotes/origin/main";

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

/// Prunes the remote branch of every line record (or only `linea`), in name
/// order, and notes in each record why its branch was kept.
pub fn podar_remotas(root: &Path, linea: Option<&str>) -> Result<Value, String> {
    let mut registros: Vec<Value> = match linea {
        Some(nombre) => vec![crate::lineas::leer(root, nombre)?],
        None => relay_log::lineas_todas(
            relay_log::lineas::connection_for(root).as_ref(),
            root,
        ),
    };
    registros.sort_by(|a, b| {
        let campo = |v: &Value| {
            v.get("linea")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        campo(a).cmp(&campo(b))
    });
    let (mut borradas, mut conservadas) = (Vec::new(), Vec::new());
    for mut ln in registros {
        if !ln.is_object() {
            continue;
        }
        let campo = |k: &str| ln.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let (project, branch, nombre) = (campo("project"), campo("branch"), campo("linea"));
        let motivo = borrar_rama_remota(&project, &branch)?;
        if let Some(mapa) = ln.as_object_mut() {
            match motivo {
                Some(m) => {
                    mapa.insert("rama-remota".into(), Value::String(m));
                    conservadas.push(nombre);
                }
                None => {
                    mapa.remove("rama-remota");
                    borradas.push(nombre);
                }
            }
        }
        relay_log::lineas::record_at(root, &ln).map_err(|e| e.to_string())?;
    }
    Ok(serde_json::json!({"borradas": borradas, "conservadas": conservadas}))
}
