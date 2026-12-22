//! `relay resolve <inbox> <pedido> approve|return "<motivo>"|discard "<motivo>"`:
//! the supervisor's single exit from an escalated order (ESTADO-ESCALADO).
//!
//! The act lives in [`relay_engine_entrega::resolve`]; this module only parses the
//! arguments and wires the real git, forge and signing identity.

use crate::identidad::Identidad;
use relay_engine_entrega::resolve::{resolver, Resolucion};
use relay_git::arbol::GitCli;
use relay_git::github::GhCli;
use std::path::Path;

fn usage() -> i32 {
    eprintln!(
        "usage: relay resolve <inbox> <pedido> approve | return \"<motivo>\" | discard \"<motivo>\""
    );
    2
}

/// `args` are what follows `resolve`: `main` strips the subcommand.
pub fn run(args: &[String]) -> i32 {
    let mut posiciones: Vec<&str> = Vec::new();
    for arg in args {
        if arg.starts_with('-') {
            return usage();
        }
        posiciones.push(arg);
    }
    let (Some(inbox), Some(pedido), Some(accion)) =
        (posiciones.first(), posiciones.get(1), posiciones.get(2))
    else {
        return usage();
    };
    // The motive may be several words: everything after the action is one.
    let motivo = (posiciones.len() > 3).then(|| posiciones[3..].join(" "));
    let relay =
        relay_core::entorno::exe_actual().unwrap_or_else(|| Path::new("relay").to_path_buf());
    let root = match relay_core::inbox::require_inbox(Path::new(inbox)) {
        Ok(root) => root,
        Err(e) => {
            eprintln!("relay resolve: {e}");
            return 1;
        }
    };
    let identidad = match crate::raiz::raiz_repo() {
        Some(repo) => Identidad::de(&repo),
        None if *accion == "approve" => {
            eprintln!("relay resolve: {}", crate::raiz::ROOT_NOT_FOUND);
            return 1;
        }
        None => Identidad::default(),
    };
    let buzon = std::env::var("AGENT_RELAY_BUZON").unwrap_or_default();
    match resolver(&Resolucion {
        pedido,
        accion,
        motivo: motivo.as_deref(),
        buzon: buzon.trim(),
        firmante: &identidad.firmante(&root),
        git: &GitCli,
        forja: &GhCli,
        relay: &relay,
    }) {
        Ok(fila) => {
            println!("{fila}");
            0
        }
        Err(e) if e.trim_start().starts_with('{') => {
            // A completed `return` whose rework left no new work under way:
            // the error carries the JSON row, which is the command's output;
            // only the exit code differs.
            println!("{e}");
            1
        }
        Err(e) => {
            eprintln!("relay resolve: {e}");
            1
        }
    }
}
