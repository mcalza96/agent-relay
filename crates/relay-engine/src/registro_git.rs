//! The git facts `registrar-pr` reads (RUST-66 B): ports `state._ancestor`,
//! `runner._previa_fusion`, `_traer_revision` and the BORRA-PYTHON check of
//! `pr_boundary` (`_neto_python`, `_exigir_neto_python`, `_es_epic_rust`,
//! `_clase_bug`).

use crate::merge_encolar::ruta_ticket;
use crate::merge_previo::en_conflicto;
use crate::registro_preview::commit;
use relay_git::arbol::Git;
use serde_json::Value;
use std::path::Path;

/// Whether `older` is an ancestor of `newer`; an unknown commit is an error.
pub fn ancestro(git: &dyn Git, project: &Path, older: &str, newer: &str) -> Result<bool, String> {
    if git
        .correr(project, &["merge-base", "--is-ancestor", older, newer])
        .is_ok()
    {
        return Ok(true);
    }
    for c in [older, newer] {
        git.correr(project, &["cat-file", "-e", &format!("{c}^{{commit}}")])
            .map_err(|_| "no se pudo comprobar la ascendencia".to_string())?;
    }
    Ok(false)
}

/// `(clean, conflicted files)` of merging `head` onto `main`, untouched tree.
pub fn previa_fusion(
    git: &dyn Git,
    project: &Path,
    main: &str,
    head: &str,
) -> Result<(bool, Vec<String>), String> {
    match git.correr(
        project,
        &["merge-tree", "--write-tree", "--no-messages", main, head],
    ) {
        Ok(_) => Ok((true, Vec::new())),
        Err(relay_git::Error::Git { detalle, .. })
            if detalle.is_empty() || detalle.contains("conflict") =>
        {
            Ok((false, en_conflicto(git, project, main, head)))
        }
        Err(e) => Err(format!(
            "no se pudo pre-chequear la fusión ({e}); no se mergeó"
        )),
    }
}

/// Fetches `pull/<pr>/head` when `head` is not local.
pub fn traer_revision(git: &dyn Git, project: &Path, pr: u64, head: &str) -> Result<(), String> {
    if commit(git, project, head).is_ok() {
        return Ok(());
    }
    git.correr(project, &["fetch", "origin", &format!("pull/{pr}/head")])
        .map(|_| ())
        .map_err(|e| e.to_string())
}

fn ticket_de(entry: &Value) -> Option<String> {
    entry
        .get("ticket")
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .or_else(|| {
            entry
                .get("id")
                .and_then(Value::as_str)
                .map(|i| i.split("--").next().unwrap_or(i).to_string())
        })
}

pub(crate) fn es_epic_rust(gestion: &Path, ticket: &str) -> bool {
    if let Some(r) = ruta_ticket(gestion, ticket) {
        return r
            .parent()
            .and_then(Path::parent)
            .and_then(Path::file_name)
            .is_some_and(|n| n == "epic-rust");
    }
    std::fs::read_to_string(gestion.join("epic-rust/STATUS.md")).is_ok_and(|t| {
        t.lines().any(|l| {
            l.strip_prefix('|')
                .and_then(|r| r.split('|').next())
                .is_some_and(|c| c.trim() == ticket)
        })
    })
}

fn clase_bug(gestion: &Path, ticket: &str) -> bool {
    ruta_ticket(gestion, ticket)
        .and_then(|r| std::fs::read_to_string(r).ok())
        .is_some_and(|t| {
            t.lines().any(|l| {
                let l = l.trim_start().to_lowercase();
                l.strip_prefix("clase:").is_some_and(|r| {
                    let r = r.trim_start();
                    r.starts_with("bug")
                        && r[3..]
                            .chars()
                            .next()
                            .is_none_or(|c| !(c.is_alphanumeric() || c == '_'))
                })
            })
        })
}

/// D-228/D-229: an epic-rust ticket shrinks Python (net < 0) and a flow
/// fix (`clase: bug`) never grows it (net <= 0); others are not measured.
pub fn exigir_neto_python(
    git: &dyn Git,
    entry: &Value,
    project: &Path,
    main: &str,
    head: &str,
) -> Result<(), String> {
    let Some(ticket) = ticket_de(entry) else {
        return Ok(());
    };
    let gestion = entry
        .get("gestion")
        .and_then(Value::as_str)
        .filter(|g| !g.is_empty());
    let Some(gestion) = gestion.map(Path::new) else {
        return Ok(());
    };
    let rust = es_epic_rust(gestion, &ticket);
    if !rust && !clase_bug(gestion, &ticket) {
        return Ok(());
    }
    let numstat = git
        .correr(
            project,
            &[
                "diff",
                "--numstat",
                "--no-renames",
                &format!("{main}...{head}"),
            ],
        )
        .map_err(|e| e.to_string())?;
    let neto = relay_rules::files::neto_python(&numstat);
    if neto < 0 || (neto == 0 && !rust) {
        return Ok(());
    }
    let regla = if rust {
        "D-228: un ticket de epic-rust borra el Python que reemplaza (neto < 0)"
    } else {
        "D-229: un arreglo del flujo no suma Python (neto <= 0)"
    };
    Err(format!(
        "registrar-pr no registra: Python de código neto {neto:+} líneas; {regla}. \
         Borra en esta PR el Python que queda de más; no se corre el gate"
    ))
}
