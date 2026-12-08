//! RUST-66 step 2: `retirar_ticket` retires a dropped/deferred ticket's undelivered
//! requests; `retirar_restos` is the sweep's retirement of a dead worktree by marker.

use crate::dev_worktree_cerrar_pasos::texto;
use crate::dev_worktree_descartar::{descartar, retirar_restos};
use relay_engine::proyeccion::recibos::leer_registro;
use relay_git::arbol::{Git, GitCli};
use relay_request::lineas_sync::metadata;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Not a delivery yet: retired with the ticket. Any other non-final state stays.
const SIN_ENTREGAR: [&str; 4] = ["encolado", "lanzado", "bloqueado", "sin_entrega"];
const FINAL: [&str; 4] = ["closed", "descartado", "superseded", "dropped"];

/// Retires every undelivered request of `ticket`; idempotent.
pub fn retirar_ticket(
    root: &Path,
    ticket: &str,
    motivo: &str,
    git: &dyn Git,
) -> Result<Value, String> {
    if motivo.trim().is_empty() {
        return Err("retirar los pedidos de un ticket exige un motivo".into());
    }
    let estado = |id: &str| {
        relay_request::recibos::recibos_con_ruta(root)
            .into_iter()
            .find(|(p, _, _)| p == id)
            .map(|(_, _, d)| texto(&d, "status").to_string())
    };
    let (mut retirados, mut conservados) = (Vec::<String>::new(), Vec::<String>::new());
    for entry in leer_registro(root) {
        let id = texto(&entry, "id");
        if texto(&entry, "ticket") != ticket
            || id.is_empty()
            || retirados.iter().chain(&conservados).any(|p| p == id)
        {
            continue;
        }
        match estado(id) {
            Some(s) if FINAL.contains(&s.as_str()) => {}
            Some(s) if !SIN_ENTREGAR.contains(&s.as_str()) => conservados.push(id.into()),
            _ => {
                descartar(root, id, motivo, git)?;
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
    let rama = format!("refs/heads/{}^{{commit}}", texto(&marca, "branch"));
    let tip = git
        .correr(Path::new(texto(&marca, "project")), &["rev-parse", &rama])
        .ok();
    retirar_restos(root, git, &marca, tip.as_deref().map(str::trim), None)?;
    Ok(marca)
}

pub fn run(args: &[String]) -> i32 {
    let f = |n: &str| crate::dev_worktree_descartar::flag(args, n);
    let root = args
        .get(1)
        .map(|r| std::path::absolute(r).unwrap_or_else(|_| PathBuf::from(r)));
    let hecho = match (&root, f("--ticket"), f("--motivo"), f("--directorio")) {
        (Some(r), Some(t), Some(m), _) => retirar_ticket(r, t, m, &GitCli),
        (Some(r), _, _, Some(d)) => retirar_dir(r, Path::new(d), &GitCli),
        _ => Err("uso: retirar_ticket <root> --ticket T --motivo M | retirar_restos <root> --directorio DIR".into()),
    };
    match hecho {
        Ok(v) => {
            // FONDO-A-EVENTOS: a retirement frees a slot.
            root.iter()
                .for_each(|r| crate::dev_worktree_cerrar::soltar_lanzador(r));
            println!("{v}");
            0
        }
        Err(e) => {
            eprintln!("error: {e}");
            2
        }
    }
}
