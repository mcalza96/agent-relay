//! The line's open PR after an integration (INTEGRAR-REGISTRA,
//! LINEA-PR-CERRADA): a PR from an earlier cycle is ignored; an open one is
//! registered over the new line head with the same code as
//! `registrar-pr --linea ... --sha`.

use relay_engine::avisos_real::EntornoReal;
use relay_engine::lanzamiento::entrada;
use relay_engine::registro_pr::{registrar, Registro};
use relay_git::arbol::GitCli;
use relay_git::github::GhCli;
use serde_json::Value;
use std::path::Path;

/// `Some(true)` open, `Some(false)` closed or merged, `None` not verifiable
/// (`_pr_sigue_abierta`).
pub fn sigue_abierta(project: &Path, pr: u64) -> Option<bool> {
    match relay_git::identidad(&GhCli, &project.to_string_lossy(), pr, true) {
        Ok(_) => Some(true),
        Err(e) if e.to_string().contains("ya no está abierto") => Some(false),
        Err(_) => None,
    }
}

/// Registers request `id` of the line on PR `pr` at `head` (`register_pr`
/// with `via_linea`).
pub fn registrar_linea(
    root: &Path,
    id: &str,
    pr: u64,
    head: &str,
    repo: &Path,
) -> Result<Value, String> {
    let project = entrada(root, id, &GitCli)?
        .get("project")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let relay = std::env::current_exe().map_err(|e| e.to_string())?;
    let entorno = EntornoReal {
        root: root.to_path_buf(),
        relay: Some(relay.clone()),
    };
    let mut forja = GhCli;
    let mut r = Registro {
        root,
        request_id: id,
        pr,
        sha: head,
        via_linea: true,
        sin_rojo: None,
        candados_ok: None,
        estado_ok: None,
        firma: None,
        tool: repo,
        cupo: crate::deploy::cupo(&project),
        git: &GitCli,
        forja: &mut forja,
        relay: &relay,
        entorno: &entorno,
    };
    registrar(&mut r)
}
