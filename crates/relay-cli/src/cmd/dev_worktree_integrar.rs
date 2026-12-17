//! `relay dev_worktree integrar <root> --pedido ID [--candados-ok MOTIVO]
//! [--completo]` (RUST-90-ESTADO): the PM merges a verified delivery into its
//! line with `merge --no-ff`, in the line's worktree. Port of
//! `worktree/lines.py::integrate`.
//!
//! Checks run under the launch lock; the merge, the receipt projection, the
//! push and the PR registration run outside it (TRANSICION-UNICA,
//! INTEGRAR-SIN-AUTOBLOQUEO: the receipt writer and `registrar` take the same
//! non-reentrant lock).

use crate::args::flag;
use relay_core::json::texto;
use relay_core::status_table::board_rows;
use relay_engine::lanzamiento::entrada;
use relay_engine::proyeccion::status::estado_escrito;
use relay_engine::sesion_dev::{bloqueo_revert, exigir_idle, harness_propio};
use relay_gate::borrados::{revisar, Salida};
use relay_git::arbol::{Git, GitCli};
use relay_request::integrar_reglas::{
    anotar_candados_ok, bajo_candado, congelada, corrige_devuelto as devuelto, pr_a_registrar,
    previas,
};
use relay_request::lineas_descarte::candado_lanzar;
use relay_request::recibo_escritor::{self, Cambio};
use relay_request::{lineas, lineas_integra};
use serde_json::{Map, Value};
use std::path::Path;

fn corrige_devuelto(entry: &Value) -> bool {
    let (gestion, ticket) = (texto(entry, "gestion"), texto(entry, "ticket"));
    if gestion.is_empty() || ticket.is_empty() {
        return false;
    }
    let estados: Vec<Option<String>> = board_rows(Path::new(gestion))
        .into_iter()
        .filter(|(t, _, _)| t == ticket)
        .map(|(_, _, celdas)| celdas.get(3).and_then(|c| estado_escrito(c)))
        .collect();
    devuelto(&estados)
}

/// `integrable.exigir` past the hold: deleted assertions stop here.
fn exigir_candados(git: &dyn Git, entry: &Value, data: &Value) -> Result<(), String> {
    let project = match texto(data, "project") {
        "" => texto(entry, "project"),
        p => p,
    };
    let commit = texto(data, "commit");
    if commit.is_empty() || !Path::new(project).join(".git").exists() {
        return Ok(());
    }
    let globs = relay_config::proyecto::leer(Path::new(project))
        .ok()
        .and_then(|c| c.tests_glob)
        .unwrap_or_else(|| relay_rules::red::TESTS_GLOB_DEFAULT.to_string());
    let ok = data.get("candados_ok").and_then(Value::as_str);
    match revisar(git, Path::new(project), commit, ok, &globs) {
        Ok(Salida::Rechazo(t)) => Err(t),
        // git could not judge the diff: closing resolves it, not a rejection.
        Ok(Salida::Pasa(_)) | Err(_) => Ok(()),
    }
}

/// Everything checked under the launch lock (the caller takes it): the
/// launch record, the receipt, the line and the frozen-PR rule.
fn comprobar(root: &Path, id: &str, propio: &str) -> Result<(Value, Value, Value), String> {
    let git = GitCli;
    let entry = entrada(root, id, &git)?;
    let data: Value = relay_log::receipt_at(root, id).ok_or("falta una entrega con commit")?;
    let nombre = previas(&entry, &data)?;
    exigir_candados(&git, &entry, &data)?;
    let ln = lineas::destino(root, nombre)
        .ok_or_else(|| format!("la línea {nombre} ya no tiene worktree: no se integra"))?;
    exigir_idle(root, &entry, Some(&data), propio)?;
    let pr = lineas::pr_de_linea(root, nombre);
    congelada(
        nombre,
        pr,
        pr.is_some() && corrige_devuelto(&entry),
        &root.display().to_string(),
    )?;
    Ok((entry, data, ln))
}

/// Integrates request `id`; returns the projected receipt.
pub fn integrar(root: &Path, id: &str, repo: &Path) -> Result<Value, String> {
    let propio = harness_propio(repo);
    let (entry, data, ln) = bajo_candado(|| candado_lanzar(root), || comprobar(root, id, &propio))?;
    let git = GitCli;
    let project = Path::new(texto(&entry, "project"));
    let tip = git
        .correr(
            project,
            &[
                "rev-parse",
                &format!("{}^{{commit}}", texto(&data, "commit")),
            ],
        )
        .map_err(|e| e.to_string())?;
    let nombre = texto(&entry, "linea");
    let hecho = lineas_integra::integrar(root, nombre, id, texto(&entry, "ticket"), tip.trim())?;
    if let Some(conflicto) = hecho.get("conflicto").and_then(Value::as_array) {
        let archivos: Vec<&str> = conflicto.iter().filter_map(Value::as_str).collect();
        let lista = if archivos.is_empty() {
            "sin archivos listados".to_string()
        } else {
            archivos.join(", ")
        };
        bloqueo_revert(root, &entry, &ln, &lista, &format!("reintegra de {id}"));
        return Err(format!(
            "conflicto al reintegrar {id} en {} ({lista}): revert abortado, línea intacta, \
             PM avisado con [bloqueo]",
            texto(&ln, "branch")
        ));
    }
    let head = texto(&hecho, "head").to_string();
    let mut datos = Map::new();
    datos.insert("linea_integrada".into(), Value::String(head.clone()));
    let cambio = Cambio {
        datos,
        esperado: Some(data),
        ..Cambio::default()
    };
    let mut proyectado = recibo_escritor::actualizar(root, id, &cambio, "integrar")?;
    let pr = pr_a_registrar(lineas::pr_abierta_de_linea(root, nombre), |pr| {
        crate::dev_worktree_integrar_pr::sigue_abierta(project, pr)
    });
    if let Some(pr) = pr {
        git.correr(project, &["push", "origin", texto(&ln, "branch")])
            .map_err(|e| e.to_string())?;
        crate::dev_worktree_integrar_pr::registrar_linea(root, id, pr, &head, repo)?;
        proyectado = relay_log::receipt_at(root, id).unwrap_or(proyectado);
    }
    Ok(proyectado)
}

/// `args` start at `integrar`.
pub fn run(args: &[String]) -> i32 {
    let root = args.iter().enumerate().skip(1).find_map(|(i, a)| {
        (!a.starts_with("--") && !matches!(args[i - 1].as_str(), "--pedido" | "--candados-ok"))
            .then_some(a)
    });
    let (Some(root), Some(id)) = (root, flag(args, "--pedido")) else {
        eprintln!("uso: relay dev_worktree integrar <root> --pedido ID [--candados-ok MOTIVO]");
        return 2;
    };
    let root = match relay_core::inbox::require_inbox(Path::new(root)) {
        Ok(buzon) => buzon,
        Err(e) => {
            eprintln!("error: {e}\n{}", crate::dev_worktree::AVISO_NO_RETIRAR);
            return 2;
        }
    };
    let resultado = (|| {
        let repo = crate::raiz::raiz_repo().ok_or(crate::raiz::ROOT_NOT_FOUND)?;
        anotar_candados_ok(&root, id, flag(args, "--candados-ok"))?;
        integrar(&root, id, &repo)
    })();
    match resultado {
        Ok(v) if args.iter().any(|a| a == "--completo") => {
            println!("{v}");
            0
        }
        Ok(v) => {
            println!("{}", crate::dev_worktree::resumir(v, &root));
            0
        }
        Err(e) => {
            eprintln!("error: {e}\n{}", crate::dev_worktree::AVISO_NO_RETIRAR);
            2
        }
    }
}
