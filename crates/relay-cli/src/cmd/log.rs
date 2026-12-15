//! `relay log import [--seco] [--inbox DIR]` (RUST-21).
//!
//! Brings receipts, signatures and the gate book into the event log.
//! `--seco` only reports: it creates and writes no database.

use relay_core::entorno::{Entorno, Sistema};
use std::path::PathBuf;

const USO_IMPORT: &str = "usage: relay log import [--seco] [--inbox DIR]";

fn usage() -> i32 {
    eprintln!("{USO_IMPORT}");
    2
}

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

/// Inbox root: an explicit `--inbox` goes through the single chokepoint
/// (a flag or an id answers the exact usage instead of creating a
/// directory under it); the environment and the working directory keep
/// today's resolution.
fn root(args: &[String]) -> Result<PathBuf, String> {
    if let Some(dir) = take(args, "--inbox") {
        return relay_core::inbox::require_inbox_arg(Some(&dir), USO_IMPORT);
    }
    let sistema = Sistema;
    let raw = sistema
        .var("RELAY_INBOX")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    Ok(relay_core::inbox::resolve_inbox(&raw))
}

/// `0` on import (or dry run), `1` on failure, `2` on misuse.
pub fn run(args: &[String]) -> i32 {
    if args.first().map(String::as_str) == Some("verify") {
        return crate::verify::run(&args[1..]);
    }
    if args.first().map(String::as_str) != Some("import") {
        return usage();
    }
    let root = match root(args) {
        Ok(resuelto) => resuelto,
        Err(texto) => {
            eprintln!("{texto}");
            return 2;
        }
    };
    let resultado = if args.iter().any(|a| a == "--seco") {
        relay_log::importar_seco(&root)
    } else {
        let ruta = relay_log::ruta_db(&root);
        match relay_log::conectar(&ruta) {
            Ok(mut base) => relay_log::importar(&mut base, &root),
            Err(e) => {
                eprintln!("relay log import: no database ({e})");
                return 1;
            }
        }
    };
    match resultado {
        Ok(informe) => {
            print!("{}", informe.a_texto());
            0
        }
        Err(e) => {
            eprintln!("relay log import: {e}");
            1
        }
    }
}
