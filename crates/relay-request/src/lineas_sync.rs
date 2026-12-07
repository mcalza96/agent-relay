//! Bring a PM line up to date with `origin/main` (`linea sincronizar`), and
//! the line worktree identity check every line operation runs first.
//!
//! Port of `worktree.lines.sync_line` and `_on_line` (RUST-66 tramo 3).

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::process::Command;

use relay_git::{Git, GitCli};
use serde_json::{json, Value};

const MAIN: &str = "refs/remotes/origin/main";
const MARKER: &str = "scrum-dev.json";

/// The worktree's gitdir, from its `.git` pointer file.
pub(crate) fn gitdir(directory: &Path) -> Option<PathBuf> {
    let texto = std::fs::read_to_string(directory.join(".git")).ok()?;
    let sufijo = texto.trim().strip_prefix("gitdir: ")?;
    std::fs::canonicalize(directory.join(sufijo)).ok()
}

/// The cycle's marker of a worktree, only when it names this directory.
fn metadata(directory: &Path) -> Result<Option<Value>, String> {
    let Some(marker) = gitdir(directory).map(|g| g.join(MARKER)) else {
        return Ok(None);
    };
    let Ok(texto) = std::fs::read_to_string(&marker) else {
        return Ok(None);
    };
    let datos: Value = serde_json::from_str(&texto).map_err(|e| e.to_string())?;
    let propio = std::fs::canonicalize(directory)
        .ok()
        .map(|p| p.to_string_lossy().to_string());
    if datos.get("directory").and_then(Value::as_str) != propio.as_deref() {
        return Err("metadata de worktree inconsistente".to_string());
    }
    Ok(Some(datos))
}

fn correr(dir: &Path, args: &[&str]) -> Result<String, String> {
    GitCli
        .correr(dir, args)
        .map(|s| s.trim().to_string())
        .map_err(|e| e.to_string())
}

/// `git merge-base --is-ancestor`: rc 0 yes, rc 1 no, anything else fails.
pub(crate) fn ancestro(repo: &Path, a: &str, b: &str) -> Result<bool, String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["merge-base", "--is-ancestor", a, b])
        .output()
        .map_err(|e| e.to_string())?;
    match out.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(String::from_utf8_lossy(&out.stderr).trim().to_string()),
    }
}

/// `_on_line`: the line's worktree is the cycle's, on its branch, with no
/// merge in progress and nothing uncommitted. Returns its HEAD.
pub fn en_linea(ln: &Value) -> Result<String, String> {
    let campo = |k: &str| ln.get(k).and_then(Value::as_str).unwrap_or("");
    let (directory, branch) = (Path::new(campo("directory")), campo("branch"));
    let meta = metadata(directory)?;
    if meta
        .as_ref()
        .and_then(|m| m.get("branch"))
        .and_then(Value::as_str)
        != Some(branch)
    {
        return Err("metadata de la línea no coincide".to_string());
    }
    if correr(directory, &["symbolic-ref", "HEAD"])? != format!("refs/heads/{branch}") {
        return Err(format!("el worktree de la línea no está en {branch}"));
    }
    if correr(directory, &["rev-parse", "-q", "--verify", "MERGE_HEAD"]).is_ok() {
        return Err(format!(
            "merge en curso en {}: resuelve, haz git add y git commit, y repite",
            directory.display()
        ));
    }
    let sucios = correr(
        directory,
        &[
            "status",
            "--porcelain",
            "--untracked-files=all",
            ":!target/",
        ],
    )?;
    if !sucios.is_empty() {
        let lista: Vec<&str> = sucios
            .lines()
            .map(|l| l.get(3..).unwrap_or("").trim())
            .collect();
        return Err(format!(
            "el worktree tiene cambios sin commit o archivos sin seguimiento: {}",
            lista.join(", ")
        ));
    }
    correr(directory, &["rev-parse", "HEAD"])
}

/// `linea sincronizar`: fetch main outside the lock, then under it merge
/// `origin/main` into the line when it is behind. On a conflict the merge is
/// left for the PM to resolve, or with `abortar` aborted inside the lock.
pub fn sincronizar_linea(root: &Path, nombre: &str, abortar: bool) -> Result<Value, String> {
    let ruta = crate::lineas::ruta(root, nombre)?;
    let leer = || -> Result<Value, String> {
        let texto =
            std::fs::read_to_string(&ruta).map_err(|_| format!("la línea {nombre} no existe"))?;
        serde_json::from_str(&texto).map_err(|e| e.to_string())
    };
    let proyecto = leer()?
        .get("project")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    correr(Path::new(&proyecto), &["fetch", "origin", "main"])?;
    let _candado = crate::lineas_descarte::candado_lanzar(root)?;
    let ln = leer()?;
    en_linea(&ln)?;
    let campo = |k: &str| ln.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let (project, directory, branch) = (campo("project"), campo("directory"), campo("branch"));
    let (repo, dir) = (Path::new(&project), Path::new(&directory));
    let main = correr(repo, &["rev-parse", MAIN])?;
    let head = correr(dir, &["rev-parse", "HEAD"])?;
    if !ancestro(repo, &main, &head)? {
        let mensaje = format!(
            "Sincroniza {branch} con main {}",
            &main[..12.min(main.len())]
        );
        if correr(dir, &["merge", "--no-ff", "-m", &mensaje, &main]).is_err() {
            if !abortar {
                return Err(format!(
                    "conflicto al sincronizar {branch} con main: resuélvelo en {directory}, \
                     haz git add y git commit, y repite linea sincronizar"
                ));
            }
            let archivos = correr(dir, &["diff", "--name-only", "--diff-filter=U"])?;
            correr(dir, &["merge", "--abort"])?;
            if correr(dir, &["rev-parse", "HEAD"])? != head {
                return Err(format!(
                    "conflicto al sincronizar {branch}; merge abortado pero la línea cambió de SHA"
                ));
            }
            let detalle = if archivos.is_empty() {
                "sin archivos listados".to_string()
            } else {
                archivos.lines().collect::<Vec<_>>().join(", ")
            };
            return Err(format!(
                "conflicto al sincronizar {branch} con origin/main; merge abortado, \
                 línea intacta ({}): {detalle}",
                &head[..12.min(head.len())]
            ));
        }
    }
    Ok(json!({"linea": nombre, "head": correr(dir, &["rev-parse", "HEAD"])?, "main": main}))
}
