//! `relay dev_worktree entregar <root> --pedido ID --commit SHA [--regate MOTIVO] [--revisar] [--completo]`
//! (RUST-ENTREGAR-NATIVO): native port of `worktree/delivery.py::deliver`
//! (+ `completar`, + the `base_red` red-base lane). Every check runs
//! in-process through relay-engine/gate/request; nothing shells to Python.
//!
//! Intentional deviations from the Python step (also listed in the ticket
//! report): the AST frontera reconcile (`_conciliar_frontera`) has no native
//! counterpart (`gate/boundary.py` stays Python until RUST-94), so the
//! `inherited` receipt annotation is always empty and a new AST violation is
//! caught one step later, at `registrar-pr` (`checks_registro` still runs
//! `pr_boundary`). Usage errors answer in the native `uso:` style; the exit
//! code stays 2 with the same «No retires manualmente» trailer.

#![forbid(unsafe_code)]

use crate::args::flag;
use relay_engine::delivery::{self};
use relay_engine::delivery_check::{quick, reglas, Reglas};
use relay_engine::lanzamiento::entrada;
use relay_git::arbol::GitCli;
use relay_request::recibo_escritor::{self, Cambio};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

use crate::dev_worktree_entregar_pasos::{self as pasos, SUFIJO};
use relay_core::json::texto;

fn falla(motivo: &str) -> i32 {
    eprintln!("error: {motivo}\n{}", crate::dev_worktree::AVISO_NO_RETIRAR);
    2
}

/// The delivery itself (`deliver`): every rule at once, then the cached
/// green, the gate record, or the queued gate.
fn entregar(
    root: &Path,
    id: &str,
    commit: &str,
    regate: Option<&str>,
    revisar: bool,
) -> Result<Value, String> {
    let git = GitCli;
    let entry = match entrada(root, id, &git) {
        Ok(e) => delivery::live_entry(e)?,
        // RETRY-CON-DEV-VIVO: a queued request has no launch record and no
        // worktree yet, but the commit already exists on a branch of the
        // ticket. Route only when the order actually sits in the launcher
        // queue (pending `.json` file); unknown ids keep the refusal the
        // worktree lane always gave.
        Err(e)
            if e == "pedido sin lanzamiento único registrado"
                || e == "pedido sin worktree administrado verificable" =>
        {
            if relay_log::queue_entry_at(root, id).is_some_and(|q| q.suffix == ".json") {
                return crate::dev_worktree_entregar_encolado::entregar_encolado(
                    root, id, commit, regate, revisar,
                );
            }
            return Err(e);
        }
        Err(e) => return Err(e),
    };
    let project = PathBuf::from(texto(&entry, "project"));
    let dir = PathBuf::from(texto(&entry, "directory"));
    let casa = relay_core::entorno::casa();
    let actual = std::env::current_dir().map_err(|e| format!("entregar: no hay cwd ({e})"))?;
    let (entry, sha, errores, avisos) =
        delivery::validate(&git, entry, commit, &actual, casa.as_deref())?;
    for aviso in &avisos {
        println!("{aviso}");
    }
    if !errores.is_empty() {
        return Err(errores.join("\n"));
    }
    // RETRY-TRAE-DEVOLUCION: entregar el mismo HEAD que una devolución
    // previa del ticket se rechaza nombrando esa devolución.
    let ticket_pedido = relay_engine::launch_check::ticket_of(
        id,
        Some(texto(&entry, "ticket")).filter(|t| !t.is_empty()),
    );
    if let Some(rechazo) =
        relay_engine::lanzador::devolucion::rechazo_sha(root, &ticket_pedido, id, &sha)
    {
        return Err(rechazo);
    }
    let rapidas = quick(&project, &dir)?;
    if !rapidas.ok {
        let detalle = rapidas.output.trim();
        let fase = rapidas.phase.as_deref().unwrap_or("?");
        if rapidas.timeout {
            return Err(format!(
                "entrega rechazada: fase rápida excedió el tope ({fase}):\n{detalle}. {SUFIJO}"
            ));
        }
        return Err(format!(
            "entrega rechazada: fase rápida en rojo ({fase}):\n{detalle}. {SUFIJO}"
        ));
    }
    let base = texto(&entry, "base").to_string();
    let dir_texto = texto(&entry, "directory").to_string();
    let dir_ref = if dir_texto.is_empty() {
        &project
    } else {
        Path::new(&dir_texto)
    };
    let reglas = reglas(&project, &base, &sha, Some(dir_ref))?;
    let (reglas_avisos, es_roja_timeout, tope_txt, rechazo_txt, fallos_txt) = match &reglas {
        Reglas::Pasa { avisos } => (avisos.clone(), None, String::new(), None, Vec::new()),
        Reglas::Expiro { avisos, tope_s } => (
            avisos.clone(),
            Some(()),
            tope_s.to_string(),
            None,
            Vec::new(),
        ),
        Reglas::Rechazo {
            motivo,
            fallos,
            avisos,
        } => (
            avisos.clone(),
            None,
            String::new(),
            Some(motivo.clone()),
            fallos.clone(),
        ),
    };
    for aviso in &reglas_avisos {
        println!("{aviso}");
    }
    if es_roja_timeout.is_some() || rechazo_txt.is_some() {
        if es_roja_timeout.is_some() {
            let tope = tope_txt;
            if revisar {
                return Err(format!(
                    "entrega no verificada: reglas excedieron el tope de {tope} s; \
                     repite la revisión. {SUFIJO}"
                ));
            }
            let mut datos = Map::new();
            datos.insert("commit".into(), Value::String(sha.clone()));
            datos.insert("reglas".into(), Value::from("revisar"));
            datos.insert(
                "motivo".into(),
                Value::String(format!("reglas excedieron el tope de {tope} s bajo carga")),
            );
            let recibo = recibo_escritor::actualizar(
                root,
                id,
                &Cambio {
                    a: Some("queued".into()),
                    datos,
                    ..Cambio::default()
                },
                "relay-cli",
            )?;
            println!(
                "queued: rules timed out under load; the engine re-runs them and enqueues the gate on pass"
            );
            return Ok(recibo);
        }
        let refusal =
            rechazo_txt.unwrap_or_else(|| "entrega rechazada: reglas en rojo".to_string());
        let fallos = fallos_txt;
        if revisar || fallos.is_empty() {
            return Err(refusal);
        }
        if let Some(recibo) = pasos::rojo_de_base(root, id, &entry, &sha, &refusal, &fallos)? {
            return Ok(recibo);
        }
        return Err(refusal);
    }
    if revisar {
        return Ok(json!({"id": id, "sha": sha, "status": "listo-para-entregar"}));
    }
    pasos::remate_entrega(root, id, &entry, &sha, regate, &|puerta| {
        pasos::completar(root, id, &sha, puerta)
    })
}

/// `args` start at `entregar`.
pub fn run(args: &[String]) -> i32 {
    let positional: Vec<&String> = args
        .iter()
        .enumerate()
        .skip(1)
        .filter(|(i, a)| {
            !a.starts_with("--")
                && !matches!(args[i - 1].as_str(), "--pedido" | "--commit" | "--regate")
        })
        .map(|(_, a)| a)
        .collect();
    let (root, pedido, commit) = match positional[..] {
        [root] => (
            root.as_str(),
            flag(args, "--pedido"),
            flag(args, "--commit"),
        ),
        _ => {
            eprintln!(
                "uso: relay dev_worktree entregar <root> --pedido ID --commit SHA \
                 [--regate MOTIVO] [--revisar] [--completo]"
            );
            return 2;
        }
    };
    let (Some(id), Some(sha)) = (pedido, commit) else {
        eprintln!(
            "uso: relay dev_worktree entregar <root> --pedido ID --commit SHA \
             [--regate MOTIVO] [--revisar] [--completo]"
        );
        return 2;
    };
    if root.trim().is_empty() || id.trim().is_empty() || sha.trim().is_empty() {
        eprintln!(
            "uso: relay dev_worktree entregar <root> --pedido ID --commit SHA \
             [--regate MOTIVO] [--revisar] [--completo]"
        );
        return 2;
    }
    let root = match relay_core::inbox::require_inbox(Path::new(root)) {
        Ok(buzon) => buzon,
        Err(e) => return falla(&e),
    };
    match entregar(
        &root,
        id,
        sha,
        flag(args, "--regate"),
        args.iter().any(|a| a == "--revisar"),
    ) {
        Ok(valor) => {
            if args.iter().any(|a| a == "--completo") {
                println!("{valor}");
            } else {
                println!("{}", crate::dev_worktree::resumir(valor, &root));
            }
            // A finished dev may free a machine slot: the projects refused
            // for quota wake at once instead of waiting for their deadline.
            // `--revisar` ends nothing, so it wakes nobody.
            if !args.iter().any(|a| a == "--revisar") {
                relay_engine::lanzador::reintento::despertar_rechazados(
                    relay_core::entorno::agent_relay_dir().as_deref(),
                );
            }
            0
        }
        Err(e) => falla(&e),
    }
}
