//! Steps of `relay dev_worktree cerrar --pedido` (RUST-66 step 2, MD-4):
//! ports of `close._ya_cerrado`, `_releer_ya_cerrado`, `_preview_extra`,
//! `state.cabeza_o_huerfano`, `_retirar_worktree`, `_manual` and
//! `branch_guard.delete_branch_if_free` (porcelain guard only, as `close`
//! called it).

use relay_engine::cierre_main::ancestro;
use relay_engine::delivery::dirty;
use relay_engine::lanzamiento::ubicacion;
use relay_engine::proyeccion::recibos::leer_registro;
use relay_git::arbol::Git;
use relay_request::close::verificar_cierre;
use relay_request::lineas_sync::{gitdir, metadata};
use relay_request::recibo_escritor::{self, Cambio};
use relay_request::retiro::guardia_porcelana;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

pub(crate) fn texto<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

pub(crate) fn leer(ruta: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(ruta).ok()?).ok()
}

/// A `closed` receipt: success untouched when its `verified` is in `sha`.
pub(crate) fn ya_cerrado(
    git: &dyn Git,
    project: &Path,
    data: Value,
    sha: &str,
) -> Result<Value, String> {
    let verificado = Some(texto(&data, "verified")).filter(|v| !v.is_empty());
    let en_main = match verificado {
        Some(v) => ancestro(git, project, v, sha)?,
        None => false,
    };
    verificar_cierre(verificado, sha, en_main).map_err(|e| e.to_string())?;
    Ok(data)
}

/// Re-read before each final transition: another close that won returns its receipt.
pub(crate) fn releer_ya_cerrado(
    git: &dyn Git,
    ruta: &Path,
    project: &Path,
    sha: &str,
) -> Result<Option<Value>, String> {
    match leer(ruta) {
        Some(actual) if texto(&actual, "status") == "closed" => {
            ya_cerrado(git, project, actual, sha).map(Some)
        }
        _ => Ok(None),
    }
}

/// Moves the receipt to `a`, merging `datos`; `esperado` is the CAS photo.
pub(crate) fn transicionar(
    root: &Path,
    id: &str,
    a: &str,
    datos: Map<String, Value>,
    esperado: Option<Value>,
) -> Result<Value, String> {
    let cambio = Cambio {
        a: Some(a.to_string()),
        datos,
        esperado,
        ..Cambio::default()
    };
    recibo_escritor::actualizar(root, id, &cambio, "cerrar")
}

/// The worktree's HEAD, or an orphan (HEAD on a missing ref) when `permitir`.
pub(crate) fn cabeza_o_huerfano(
    git: &dyn Git,
    dir: &Path,
    permitir: bool,
) -> Result<(Option<String>, bool), String> {
    let Ok(cabeza) = git.correr(dir, &["rev-parse", "HEAD"]) else {
        if !permitir {
            return Err("el worktree tiene cambios sin commit o archivos sin seguimiento".into());
        }
        return Ok((None, true));
    };
    dirty(git, dir)?;
    Ok((Some(cabeza.trim().to_string()), false))
}

/// The preview's cwd when it is an extra detached worktree, checked.
pub(crate) fn preview_extra(
    git: &dyn Git,
    entry: &Value,
    data: &Value,
) -> Result<Option<PathBuf>, String> {
    let Some(preview) = data.get("preview").filter(|p| p.is_object()) else {
        return Ok(None);
    };
    let cwd = texto(preview, "cwd");
    if cwd == texto(entry, "directory") || !Path::new(cwd).exists() {
        return Ok(None);
    }
    let dir = Path::new(cwd);
    let leer = |args: &[&str]| git.correr(dir, args).map(|s| s.trim().to_string()).ok();
    if gitdir(dir).is_none()
        || metadata(dir).map_or(true, |m| m.is_some())
        || leer(&["rev-parse", "--abbrev-ref", "HEAD"]).as_deref() != Some("HEAD")
        || leer(&["rev-parse", "HEAD"]).as_deref() != Some(texto(preview, "sha"))
    {
        return Err("el worktree de preview cambió; se conserva".into());
    }
    Ok(Some(dir.to_path_buf()))
}

/// Removes the worktree (and its own `target/`); `forzado` removes it dirty.
/// A refused plain remove locks it «cierre incompleto» and fails.
pub(crate) fn retirar_worktree(
    git: &dyn Git,
    project: &Path,
    dir: &Path,
    forzado: bool,
) -> Result<(), String> {
    let _ = std::fs::remove_dir_all(dir.join("target"));
    if !dir.exists() {
        return Ok(());
    }
    let d = dir.to_string_lossy();
    let _ = git.correr(project, &["worktree", "unlock", &d]);
    let mut args = vec!["worktree", "remove"];
    if forzado {
        args.push("--force");
    }
    args.push(&d);
    git.correr(project, &args).map(|_| ()).map_err(|e| {
        let _ = git.correr(
            project,
            &["worktree", "lock", "--reason", "cierre incompleto", &d],
        );
        e.to_string()
    })
}

/// Deletes `referencia` at `tip` unless another checkout holds it.
pub(crate) fn borrar_rama_si_libre(
    git: &dyn Git,
    project: &Path,
    referencia: &str,
    tip: &str,
    excluir: &Path,
) -> Result<(), String> {
    let porcelana = git
        .correr(project, &["worktree", "list", "--porcelain"])
        .map_err(|e| e.to_string())?;
    let excluir = excluir.to_string_lossy();
    if let Some(ajeno) = guardia_porcelana(&porcelana, referencia, Some(&excluir)) {
        eprintln!("no se borra {referencia}: sigue en checkout en {ajeno}");
        return Ok(());
    }
    git.correr(project, &["update-ref", "-d", referencia, tip])
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Projects this inbox already knows: launches, receipts, queue and lines.
fn proyectos(root: &Path) -> Vec<String> {
    let mut vistos: Vec<String> = Vec::new();
    let mut agrega = |v: &Value| {
        let p = texto(v, "project");
        if !p.is_empty() && !vistos.iter().any(|x| x == p) {
            vistos.push(p.to_string());
        }
    };
    leer_registro(root).iter().for_each(&mut agrega);
    for (carpeta, sufijos) in [
        (".lanzar", &[".delivery", ".json"][..]),
        (".lineas", &[".json"][..]),
    ] {
        let Ok(dir) = std::fs::read_dir(root.join(carpeta)) else {
            continue;
        };
        let mut rutas: Vec<PathBuf> = dir.flatten().map(|e| e.path()).collect();
        rutas.sort();
        for ruta in rutas {
            let nombre = ruta.to_string_lossy();
            if sufijos.iter().any(|s| nombre.ends_with(s)) {
                if let Some(v) = leer(&ruta) {
                    agrega(&v);
                }
            }
        }
    }
    vistos
}

/// The entry of a managed worktree with no launch nor receipt (DREAM-R1,
/// D-12): only its marker brings project, base and directory.
pub(crate) fn manual(root: &Path, id: &str) -> Option<Value> {
    proyectos(root).into_iter().find_map(|project| {
        let (dir, rama) = ubicacion(Path::new(&project), id);
        let meta = metadata(&dir).ok().flatten()?;
        let d = dir.to_string_lossy();
        let coincide = [
            ("id", id),
            ("project", &project),
            ("branch", &rama),
            ("directory", &d),
        ]
        .iter()
        .all(|(k, v)| texto(&meta, k) == *v);
        (coincide && !texto(&meta, "base").is_empty()).then(|| {
            serde_json::json!({"id": id, "project": project, "branch": rama,
                "base": texto(&meta, "base"), "gestion": meta.get("gestion"),
                "directory": d})
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use relay_git::arbol::FalsoGit;

    #[test]
    fn an_orphan_head_only_passes_when_the_tip_is_in_main() {
        let git = FalsoGit::default();
        assert_eq!(
            cabeza_o_huerfano(&git, Path::new("/wt"), true),
            Ok((None, true))
        );
        assert!(cabeza_o_huerfano(&git, Path::new("/wt"), false)
            .is_err_and(|e| e.contains("cambios sin commit")));
    }

    #[test]
    fn a_closed_receipt_needs_its_verified_inside_the_integrated_sha() {
        let git = FalsoGit::default().con("merge-base --is-ancestor v1 s1", Ok(""));
        let data = serde_json::json!({"status": "closed", "verified": "v1"});
        assert!(ya_cerrado(&git, Path::new("/p"), data.clone(), "s1").is_ok());
        let sin = serde_json::json!({"status": "closed"});
        assert!(ya_cerrado(&git, Path::new("/p"), sin, "s1")
            .is_err_and(|e| e.contains("el recibo sigue verified")));
    }

    #[test]
    fn the_branch_stays_while_another_checkout_holds_it() {
        let git = FalsoGit::default().con(
            "worktree list --porcelain",
            Ok("worktree /otro\nHEAD t\nbranch refs/heads/dev/x\n"),
        );
        assert_eq!(
            borrar_rama_si_libre(
                &git,
                Path::new("/p"),
                "refs/heads/dev/x",
                "t",
                Path::new("/wt")
            ),
            Ok(())
        );
        let libre = FalsoGit::default()
            .con(
                "worktree list --porcelain",
                Ok("worktree /p\nbranch refs/heads/main\n"),
            )
            .con("update-ref -d refs/heads/dev/x t", Ok(""));
        assert_eq!(
            borrar_rama_si_libre(
                &libre,
                Path::new("/p"),
                "refs/heads/dev/x",
                "t",
                Path::new("/wt")
            ),
            Ok(())
        );
    }

    #[test]
    fn a_close_that_lost_the_race_returns_the_winner_receipt() -> Result<(), String> {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let ruta = dir.path().join("p.delivery");
        let git = FalsoGit::default().con("merge-base --is-ancestor v1 s1", Ok(""));
        std::fs::write(&ruta, r#"{"status": "verified", "verified": "v1"}"#)
            .map_err(|e| e.to_string())?;
        assert_eq!(
            releer_ya_cerrado(&git, &ruta, Path::new("/p"), "s1"),
            Ok(None)
        );
        let ganador = serde_json::json!({"status": "closed", "verified": "v1"});
        std::fs::write(&ruta, ganador.to_string()).map_err(|e| e.to_string())?;
        assert_eq!(
            releer_ya_cerrado(&git, &ruta, Path::new("/p"), "s1"),
            Ok(Some(ganador))
        );
        Ok(())
    }

    #[test]
    fn a_preview_in_the_request_worktree_is_not_an_extra() {
        let git = FalsoGit::default();
        let entry = serde_json::json!({"directory": "/wt"});
        let data = serde_json::json!({"preview": {"cwd": "/wt", "sha": "s"}});
        assert_eq!(preview_extra(&git, &entry, &data), Ok(None));
        assert_eq!(
            preview_extra(&git, &entry, &serde_json::json!({})),
            Ok(None)
        );
    }
}
