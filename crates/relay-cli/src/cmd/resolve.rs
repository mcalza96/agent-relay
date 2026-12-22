//! `relay resolve <inbox> <pedido> approve|return "<motivo>"|discard "<motivo>"`:
//! the supervisor's single exit from an escalated order (ESTADO-ESCALADO).
//!
//! The act lives in [`relay_engine_entrega::resolve`]; this module only parses the
//! arguments and wires the real git and forge.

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
    match relay_engine_entrega::resolve::resolver(
        Path::new(inbox),
        pedido,
        accion,
        motivo.as_deref(),
        &GitCli,
        &GhCli,
        &relay,
    ) {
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
