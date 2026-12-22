//! `retirar_ticket` retires a dropped/deferred ticket's undelivered requests;
//! `retirar_restos` is the sweep's retirement of a dead worktree by marker.

use crate::dev_worktree_descartar::descartar;
use relay_core::json::texto;
use relay_engine_motor::cierre::retirar_restos;
use relay_git::arbol::{Git, GitCli};
use relay_request::worktree_marca::metadata;
use serde_json::{json, Value};
use std::path::Path;

pub fn uso() -> String {
    format!(
        "usage: retirar_ticket <root> --ticket T --causa {} | retirar_restos <root> --directorio DIR",
        relay_log::revision_choice_syntax()
    )
}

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
        relay_log::parse_revision_cause(cause.trim()).ok_or_else(relay_log::discard_usage)?;
    let estado = |id: &str| {
        relay_log::receipts_with_path_at(root)
            .into_iter()
            .find(|(p, _, _)| p == id)
            .map(|(_, _, d)| texto(&d, "status").to_string())
    };
    let (mut retirados, mut conservados, mut ramas) = (
        Vec::<String>::new(),
        Vec::<String>::new(),
        Vec::<String>::new(),
    );
    for entry in relay_log::launches_at(root) {
        let id = texto(&entry, "id");
        if texto(&entry, "ticket") != ticket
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
                let hecho = descartar(root, id, cause, git)?;
                for r in hecho
                    .get("ramas_conservadas")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                {
                    if !ramas.iter().any(|x| x == r) {
                        ramas.push(r.to_string());
                    }
                }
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
        json!({"ticket": ticket, "retirados": retirados, "conservados": conservados, "ramas_conservadas": ramas, "aviso": aviso}),
    )
}

/// The terminal receipt naming `dir` (by its `directory` field, or by the
/// order id its basename spells): the one retire path also serves a
/// leftover directory whose dev marker is gone (CAUSAS-Y-DESCARTE 19:00).
fn recibo_terminal_de(root: &Path, dir: &Path) -> Option<(String, Value)> {
    let nombre = dir.file_name()?.to_str()?;
    relay_log::receipts_with_path_at(root)
        .into_iter()
        .find(|(pid, _, d)| {
            texto(d, "directory") == dir.to_string_lossy()
                || (pid == nombre && texto(d, "directory").is_empty())
        })
        .filter(|(_, _, d)| {
            matches!(
                relay_log::consultas::normalizar(texto(d, "status")),
                "closed" | "discarded" | "superseded" | "dropped"
            )
        })
        .map(|(pid, _, d)| (pid, d))
}

/// Retires the worktree at `dir` and its branch at the tip read before.
pub fn retirar_dir(root: &Path, dir: &Path, git: &dyn Git) -> Result<Value, String> {
    let marca = match metadata(dir)? {
        Some(m) => m,
        None => {
            let (pid, mut recibo) =
                recibo_terminal_de(root, dir).ok_or("el worktree no tiene marcador de dev")?;
            if texto(&recibo, "directory").is_empty() {
                if let Some(m) = recibo.as_object_mut() {
                    m.insert(
                        "directory".into(),
                        Value::String(dir.to_string_lossy().into_owned()),
                    );
                }
            }
            return relay_engine_motor::cierre::retirar_terminal(root, git, &pid, &recibo);
        }
    };
    let rama = format!("refs/heads/{}^{{commit}}", texto(&marca, "branch"));
    let tip = git
        .correr(Path::new(texto(&marca, "project")), &["rev-parse", &rama])
        .ok();
    let conservadas = retirar_restos(root, git, &marca, tip.as_deref().map(str::trim), None)?;
    let mut marca = marca;
    if let Some(mapa) = marca.as_object_mut() {
        mapa.insert(
            "ramas_conservadas".into(),
            Value::Array(conservadas.into_iter().map(Value::String).collect()),
        );
    }
    Ok(marca)
}

pub fn run(args: &[String]) -> i32 {
    let f = |n: &str| crate::args::flag(args, n);
    let root = match args.get(1) {
        Some(r) => match relay_core::inbox::require_inbox(std::path::Path::new(r)) {
            Ok(buzon) => Some(buzon),
            Err(e) => {
                eprintln!("error: {e}");
                return 2;
            }
        },
        None => None,
    };
    let hecho = match (&root, f("--ticket"), f("--causa"), f("--directorio")) {
        (Some(r), Some(t), Some(c), _) if relay_log::parse_revision_cause(c).is_some() => {
            retirar_ticket(r, t, c, &GitCli)
        }
        (Some(_), Some(_), Some(_), _) => Err(relay_log::discard_usage()),
        (Some(r), _, _, Some(d)) => retirar_dir(r, Path::new(d), &GitCli),
        _ => Err(uso()),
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
