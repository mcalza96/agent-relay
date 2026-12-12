//! `retirar_ticket` retires a dropped/deferred ticket's undelivered
//! requests; `retirar_restos` is the sweep's retirement of a dead worktree by marker.

use crate::dev_worktree_descartar::{descartar, retirar_restos};
use relay_core::json::{texto, texto_string};
use relay_engine::proyeccion::recibos::leer_registro;
use relay_git::arbol::{Git, GitCli};
use relay_request::lineas_sync::metadata;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Not a delivery yet: retired with the ticket. Any other non-final state stays.
const SIN_ENTREGAR: [&str; 4] = ["encolado", "lanzado", "blocked", "sin_entrega"];
const FINAL: [&str; 4] = ["closed", "discarded", "superseded", "dropped"];

/// Retires every undelivered request of `ticket` with a closed `cause`; idempotent.
pub fn retirar_ticket(
    root: &Path,
    ticket: &str,
    cause: &str,
    git: &dyn Git,
) -> Result<Value, String> {
    let cause =
        relay_log::parse_relaunch_cause(cause.trim()).ok_or_else(relay_log::discard_usage)?;
    let estado = |id: &str| {
        relay_log::receipts_with_path_at(root)
            .into_iter()
            .find(|(p, _, _)| p == id)
            .map(|(_, _, d)| texto_string(&d, "status").unwrap_or_default())
    };
    let (mut retirados, mut conservados) = (Vec::<String>::new(), Vec::<String>::new());
    for entry in leer_registro(root) {
        let id = texto(&entry, "id").unwrap_or("");
        if texto(&entry, "ticket").unwrap_or("") != ticket
            || id.is_empty()
            || retirados.iter().chain(&conservados).any(|p| p == id)
        {
            continue;
        }
        match estado(id) {
            Some(s) if FINAL.contains(&relay_log::consultas::normalizar(s.as_str())) => {}
            Some(s) if !SIN_ENTREGAR.contains(&relay_log::consultas::normalizar(s.as_str())) => {
                conservados.push(id.into())
            }
            _ => {
                descartar(root, id, cause, git)?;
                retirados.push(id.into());
            }
        }
    }
    let aviso = if conservados.is_empty() {
        String::new()
    } else {
        format!("; conservado {} (entrega con PR)", conservados.join(", "))
    };
    Ok(
        json!({"ticket": ticket, "retirados": retirados, "conservados": conservados, "aviso": aviso}),
    )
}

/// Retires the worktree at `dir` and its branch at the tip read before.
pub fn retirar_dir(root: &Path, dir: &Path, git: &dyn Git) -> Result<Value, String> {
    let marca = metadata(dir)?.ok_or("el worktree no tiene marcador de dev")?;
    let rama = format!(
        "refs/heads/{}^{{commit}}",
        texto(&marca, "branch").unwrap_or("")
    );
    let tip = git
        .correr(
            Path::new(texto(&marca, "project").unwrap_or("")),
            &["rev-parse", &rama],
        )
        .ok();
    retirar_restos(root, git, &marca, tip.as_deref().map(str::trim), None)?;
    Ok(marca)
}

pub fn run(args: &[String]) -> i32 {
    let f = |n: &str| crate::args::flag(args, n);
    let root = args
        .get(1)
        .map(|r| std::path::absolute(r).unwrap_or_else(|_| PathBuf::from(r)));
    let hecho = match (&root, f("--ticket"), f("--causa"), f("--directorio")) {
        (Some(r), Some(t), Some(c), _) => match relay_log::parse_relaunch_cause(c) {
            Some(_) => retirar_ticket(r, t, c, &GitCli),
            None => Err(relay_log::discard_usage()),
        },
        (Some(r), _, _, Some(d)) => retirar_dir(r, Path::new(d), &GitCli),
        _ => Err(format!(
            "usage: retirar_ticket <root> --ticket T --causa {} | retirar_restos <root> --directorio DIR",
            relay_log::choice_syntax()
        )),
    };
    match hecho {
        Ok(v) => {
            println!("{v}");
            0
        }
        Err(e) => {
            eprintln!("error: {e}");
            2
        }
    }
}
