//! Physical retire of a PM line: worktree, local branch and remote branch,
//! with the tip kept in the record (`sha_final`, `sha_remoto`).
//!
//! Port of `worktree.lines._retirar_linea` (RUST-66 tramo 3). The caller
//! holds the launch lock; this only touches git and the line record.

#![forbid(unsafe_code)]

use std::path::Path;

use relay_git::{Git, GitCli};
use serde_json::Value;

use crate::lineas_remotas::borrar_rama_remota;

/// Retires the line `ln` and writes it back merged with `estado`.
///
/// Idempotent. `forzado` removes a dirty worktree; `head` is the tip read
/// before the retire: a branch that moved since is an error, and a branch
/// already gone records `head` as its final tip.
pub fn retirar_linea(
    root: &Path,
    ln: &Value,
    estado: &Value,
    forzado: bool,
    head: Option<&str>,
) -> Result<Value, String> {
    let git = GitCli;
    let campo = |k: &str| ln.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let (project, directory, branch) = (campo("project"), campo("directory"), campo("branch"));
    let repo = Path::new(&project);
    if !directory.is_empty() && Path::new(&directory).exists() {
        if let Err(e) = git.correr(repo, &["worktree", "unlock", &directory]) {
            if !e.to_string().contains("is not locked") {
                return Err(e.to_string());
            }
        }
        let mut args = vec!["worktree", "remove", directory.as_str()];
        if forzado {
            args.push("--force");
        }
        git.correr(repo, &args).map_err(|e| e.to_string())?;
    }
    let referencia = format!("refs/heads/{branch}");
    let leer = |r: &str| {
        git.correr(repo, &["rev-parse", "--verify", r])
            .ok()
            .map(|s| s.trim().to_string())
    };
    let mut sha_final = leer(&referencia);
    let mut rescatada: Option<String> = None;
    match (&sha_final, head) {
        (Some(tip), Some(h)) if tip != h => {
            return Err("la rama avanzó durante el retiro".to_string());
        }
        (Some(tip), _) => {
            if let SuerteRama::Rescatada(rescate) =
                borrar_rama_si_libre(&git, repo, &referencia, tip, &directory, &branch)?
            {
                rescatada = Some(rescate);
            }
        }
        (None, Some(h)) => sha_final = Some(h.to_string()),
        (None, None) => {}
    }
    let sha_remoto = leer(&format!("refs/remotes/origin/{branch}"));
    let motivo = borrar_rama_remota(&project, &branch)?;
    let mut ln = ln.clone();
    let Some(mapa) = ln.as_object_mut() else {
        return Err("registro de línea sin objeto".to_string());
    };
    if let Some(extra) = estado.as_object() {
        mapa.extend(extra.clone());
    }
    if let Some(tip) = &sha_final {
        mapa.insert("sha_final".into(), Value::String(tip.clone()));
    }
    if let Some(rescate) = rescatada {
        mapa.insert("rama-rescatada".into(), Value::String(rescate));
    }
    match sha_remoto.filter(|r| Some(r) != sha_final.as_ref()) {
        Some(r) => mapa.insert("sha_remoto".into(), Value::String(r)),
        None => mapa.remove("sha_remoto"),
    };
    match motivo {
        Some(m) => mapa.insert("rama-remota".into(), Value::String(m)),
        None => mapa.remove("rama-remota"),
    };
    relay_log::lineas::record_at(root, &ln).map_err(|e| e.to_string())?;
    Ok(ln)
}

/// `branch_guard.delete_branch_if_free` without the receipt guard (lines
/// never passed one): another checkout keeps the branch in place, and a tip
/// that lives only locally (outside `origin/main` and every other remote
/// ref) moves aside under `refs/respaldo` instead of being deleted
/// (RETIRO-SIN-PERDER-COMMITS). The name goes free — a reopen reuses it —
/// but every commit keeps a ref, like the PO's hand rescue.
enum SuerteRama {
    Borrada,
    EnCheckout,
    Rescatada(String),
}

fn borrar_rama_si_libre(
    git: &GitCli,
    repo: &Path,
    referencia: &str,
    tip: &str,
    excluir: &str,
    branch: &str,
) -> Result<SuerteRama, String> {
    let porcelana = git
        .correr(repo, &["worktree", "list", "--porcelain"])
        .map_err(|e| e.to_string())?;
    if let Some(ajeno) = crate::retiro::guardia_porcelana(&porcelana, referencia, Some(excluir)) {
        eprintln!("no se borra {referencia}: sigue en checkout en {ajeno}");
        return Ok(SuerteRama::EnCheckout);
    }
    if relay_git::punta_a_salvo(git, repo, tip) {
        git.correr(repo, &["update-ref", "-d", referencia, tip])
            .map(|_| ())
            .map_err(|e| e.to_string())?;
        return Ok(SuerteRama::Borrada);
    }
    let corto = tip.get(..12).unwrap_or(tip);
    let rescate = format!("refs/respaldo/lineas/{branch}-{corto}");
    if let Ok(existe) = git.correr(repo, &["rev-parse", "--verify", &rescate]) {
        if existe.trim() != tip {
            return Err(format!(
                "{rescate} ya existe con otro tip; no se toca {referencia}"
            ));
        }
    }
    eprintln!(
        "no se borra {referencia} (tip {tip}): el tip no está en origin/main ni en \
         ninguna rama remota; se rescata en {rescate}"
    );
    git.correr(repo, &["update-ref", &rescate, tip])
        .map_err(|e| e.to_string())?;
    git.correr(repo, &["update-ref", "-d", referencia, tip])
        .map(|_| ())
        .map_err(|e| e.to_string())?;
    Ok(SuerteRama::Rescatada(rescate))
}
