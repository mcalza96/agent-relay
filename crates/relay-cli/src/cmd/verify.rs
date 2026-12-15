//! `relay log verify` (RUST-22): reports writes made outside the event log.
//!
//! The check records its own `check.tick` and consumes it as a watermark:
//! `verify` does not depend on the background sweep having run (M-26/M-95).

use relay_core::entorno::{Entorno, Reloj, Sistema};
use std::path::PathBuf;

fn take(args: &[String], flag: &str) -> Option<String> {
    let mut i = 0;
    while i + 1 < args.len() {
        if args[i] == flag {
            return Some(args[i + 1].clone());
        }
        i += 1;
    }
    None
}

const USO_VERIFY: &str = "usage: relay log verify [--inbox DIR] [--actor NAME] [--strict]";

fn root(args: &[String]) -> Result<PathBuf, String> {
    if let Some(dir) = take(args, "--inbox") {
        return relay_core::inbox::require_inbox_arg(Some(&dir), USO_VERIFY);
    }
    let sistema = Sistema;
    let raw = sistema
        .var("RELAY_INBOX")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    Ok(relay_core::inbox::resolve_inbox(&raw))
}

/// `0` on report (even with foreign writes), `1` on failure, `2` on misuse.
pub fn run(args: &[String]) -> i32 {
    if !args.is_empty() && args.iter().any(|a| a == "--help") {
        eprintln!("{USO_VERIFY}");
        return 2;
    }
    let root = match root(args) {
        Ok(resuelto) => resuelto,
        Err(texto) => {
            eprintln!("{texto}");
            return 2;
        }
    };
    let mut base = match relay_log::conectar(&relay_log::ruta_db(&root)) {
        Ok(base) => base,
        Err(e) => {
            eprintln!("relay log verify: no database ({e})");
            return 1;
        }
    };
    let sistema = Sistema;
    let instante = sistema.ahora();
    let actor = take(args, "--actor")
        .or_else(|| sistema.var("RELAY_ACTOR"))
        .unwrap_or_else(|| "relay-check".to_string());
    let siguiente: i64 = base
        .query_row("SELECT COALESCE(MAX(id), 0) + 1 FROM eventos", [], |fila| {
            fila.get(0)
        })
        .unwrap_or(1);
    let origin = format!("check.tick/{}/{}", instante.as_str(), siguiente);
    if let Err(e) =
        relay_log::registrar_latido(&mut base, "check", &actor, instante.as_str(), &origin)
    {
        eprintln!("relay log verify: cannot record the tick ({e})");
        return 1;
    }
    match relay_log::verificar(&base, &root) {
        Ok(informe) => {
            print!("{}", informe.a_texto());
            if args.iter().any(|a| a == "--estricto") && !informe.ajenas.is_empty() {
                1
            } else {
                0
            }
        }
        Err(e) => {
            eprintln!("relay log verify: {e}");
            1
        }
    }
}
