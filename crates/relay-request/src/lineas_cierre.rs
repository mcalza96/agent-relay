//! The line half of `linea cerrar` after its PR merged: which SHA integrated
//! it, which requests that PR carried, and whether the branch can retire.
//!
//! Port of the checks in `worktree.lines.close_line` (RUST-66 tramo 3c).
//! Closing each receipt (`worktree.close.close`) and bringing main up to date
//! stay in Python until close.py moves (MD-4 step 2): `close_line` calls
//! [`verificar_integrada`], syncs, calls [`decidir_cierre`], closes the
//! receipts it names and then retires or annotates the line.

#![forbid(unsafe_code)]

use std::path::Path;

use relay_git::{Git, GitCli};
use serde_json::{json, Value};

use crate::lineas_sync::en_linea;

const MAIN: &str = "refs/remotes/origin/main";

fn correr(dir: &Path, args: &[&str]) -> Result<String, String> {
    GitCli
        .correr(dir, args)
        .map(|s| s.trim().to_string())
        .map_err(|e| e.to_string())
}

fn texto<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

fn corto(sha: &str) -> &str {
    &sha[..12.min(sha.len())]
}

/// `_commit`: a hex SHA (7–40) resolved to its commit.
fn commit(repo: &Path, valor: &str) -> Result<String, String> {
    let hex = (7..=40).contains(&valor.len()) && valor.chars().all(|c| c.is_ascii_hexdigit());
    if !hex {
        return Err("se requiere un SHA de commit".to_string());
    }
    correr(repo, &["rev-parse", &format!("{valor}^{{commit}}")])
}

/// The line's non-final receipts (`records.line_requests`): the table
/// answers when it exists, the files otherwise. No traversal here.
pub(crate) fn pendientes(root: &Path, nombre: &str) -> Vec<Value> {
    if let Some(base) = crate::recibos::base_si_hay(root) {
        return relay_log::recibos_de_linea(&base, nombre)
            .unwrap_or_default()
            .into_iter()
            .map(|f| f.datos)
            .filter(|d| {
                !d.get("status").and_then(Value::as_str).is_some_and(|s| {
                    crate::register_pr::FINAL.contains(&relay_log::consultas::normalizar(s))
                })
            })
            .collect();
    }
    crate::recibos::recibos_con_ruta(root)
        .into_iter()
        .map(|(_, _, d)| d)
        .filter(|d| d.get("linea").and_then(Value::as_str) == Some(nombre))
        .filter(|d| {
            !d.get("status").and_then(Value::as_str).is_some_and(|s| {
                crate::register_pr::FINAL.contains(&relay_log::consultas::normalizar(s))
            })
        })
        .collect()
}

/// `_integrado_en`: ancestry, or (only for a merge commit) an identical tree.
/// A squash also leaves the tree identical and stays refused.
fn integrado_en(repo: &Path, commit: &str, sha: &str) -> Result<bool, String> {
    if relay_git::ancestro_cli(repo, commit, sha)? {
        return Ok(true);
    }
    let padres = correr(repo, &["rev-list", "--parents", "-n", "1", sha])?;
    if padres.split_whitespace().count() <= 2 {
        return Ok(false);
    }
    Ok(correr(repo, &["rev-parse", &format!("{commit}^{{tree}}")])?
        == correr(repo, &["rev-parse", &format!("{sha}^{{tree}}")])?)
}

/// Before syncing: resolve `integrado`, read the branch tip and the PR head
/// (given, or the first receipt's), and refuse a tip or head the merge does
/// not contain.
pub fn verificar_integrada(
    root: &Path,
    nombre: &str,
    integrado: &str,
    pr_head: Option<&str>,
) -> Result<Value, String> {
    let ln = crate::lineas::leer(root, nombre)?;
    let repo = Path::new(texto(&ln, "project"));
    let sha = commit(repo, integrado)?;
    let pr_head = pr_head
        .filter(|h| !h.is_empty())
        .map(str::to_string)
        .or_else(|| {
            pendientes(root, nombre).iter().find_map(|d| {
                d.get("pr_head")
                    .and_then(Value::as_str)
                    .filter(|h| !h.is_empty())
                    .map(str::to_string)
            })
        });
    let rama = texto(&ln, "branch");
    let head = correr(
        repo,
        &["rev-parse", "--verify", &format!("refs/heads/{rama}")],
    )
    .ok();
    match (&pr_head, &head) {
        (None, Some(h)) if !integrado_en(repo, h, &sha)? => Err(format!(
            "{rama} no está contenida en {} por ascendencia: mergea su PR con merge commit \
             (no squash ni rebase) y repite",
            corto(&sha)
        )),
        (Some(p), _) if !integrado_en(repo, p, &sha)? => Err(format!(
            "el head de la PR {} no está en ese SHA ({}): mergea con merge commit y repite",
            corto(p),
            corto(&sha)
        )),
        _ => Ok(json!({"sha": sha, "head": head, "pr_head": pr_head})),
    }
}

/// After syncing: `sha` must be on origin/main. Splits the line's requests
/// into those the PR integrated (`cerrar`) and the rest (`quedan`), keeps
/// open the live ones (`vivos`, gathered by the caller) whose work is not in
/// the PR head, and decides whether the branch retires. A branch that
/// retires must still be where it was read (`head`).
pub fn decidir_cierre(
    root: &Path,
    nombre: &str,
    sha: &str,
    head: Option<&str>,
    pr_head: Option<&str>,
    vivos: &[Value],
) -> Result<Value, String> {
    let ln = crate::lineas::leer(root, nombre)?;
    let repo = Path::new(texto(&ln, "project"));
    let en_main = correr(repo, &["rev-parse", MAIN])
        .ok()
        .map(|m| relay_git::ancestro_cli(repo, sha, &m).unwrap_or(false))
        .unwrap_or(false);
    if !en_main {
        return Err(format!(
            "--integrado {} no está en main: usa un SHA de main que contenga el merge \
             (el tip actual o un ancestro posterior al merge) y repite el cierre",
            corto(sha)
        ));
    }
    let pendientes = pendientes(root, nombre);
    let en_pr = |d: &Value| -> Result<bool, String> {
        let Some(p) = pr_head else { return Ok(true) };
        match d
            .get("linea_integrada")
            .and_then(Value::as_str)
            .filter(|i| !i.is_empty())
        {
            Some(i) => relay_git::ancestro_cli(repo, i, p),
            // Un merge web-directo nunca escribe `linea_integrada`: el commit
            // o `pr_head` del recibo ancestro del merge vale como integrado.
            None => match d
                .get("commit")
                .or_else(|| d.get("pr_head"))
                .and_then(Value::as_str)
                .filter(|c| !c.is_empty())
            {
                Some(c) => relay_git::ancestro_cli(repo, c, sha),
                None => Ok(false),
            },
        }
    };
    let mut vivos_tras = vec![];
    if pr_head.is_some() {
        for entrada in vivos {
            let id = texto(entrada, "id");
            if id.is_empty() {
                continue;
            }
            let recibo = pendientes
                .iter()
                .find(|d| texto(d, "id") == id)
                .unwrap_or(entrada);
            if !en_pr(recibo)? {
                vivos_tras.push(id.to_string());
            }
        }
    }
    let (mut cerrar, mut quedan) = (vec![], vec![]);
    for d in &pendientes {
        let id = texto(d, "id").to_string();
        if en_pr(d)? && !vivos_tras.contains(&id) {
            cerrar.push(id);
        } else {
            quedan.push(id);
        }
    }
    let fuera = match head {
        Some(h) => !relay_git::ancestro_cli(repo, h, sha)?,
        None => false,
    };
    let sin_retiro = !vivos_tras.is_empty() || fuera;
    if !sin_retiro
        && Path::new(texto(&ln, "directory")).exists()
        && Some(en_linea(&ln)?.as_str()) != head
    {
        return Err("la línea avanzó durante el cierre".to_string());
    }
    Ok(json!({"cerrar": cerrar, "quedan": quedan, "vivos": vivos_tras, "sin_retiro": sin_retiro}))
}
