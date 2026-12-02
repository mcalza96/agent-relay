//! `relay config mostrar --json` (RUST-12): foto JSON de la config vigente.
//!
//! Igual al dict de `contrato.leer` con `[topes]` en valores efectivos
//! (defaults + declarado, aviso y caída al default ante lo inválido).

use std::path::PathBuf;

/// `relay config mostrar [--json] [proyecto]`: 0 si imprime, 1 si falla.
pub fn mostrar(args: &[String]) -> i32 {
    let mut proyecto: Option<&str> = None;
    for arg in args {
        if arg == "--json" {
            continue;
        } else if arg.starts_with('-') || proyecto.is_some() {
            eprintln!("uso: relay config mostrar [--json] [proyecto]");
            return 2;
        } else {
            proyecto = Some(arg);
        }
    }
    let base = match &proyecto {
        Some(p) => PathBuf::from(p),
        None => match std::env::current_dir() {
            Ok(dir) => dir,
            Err(e) => {
                eprintln!("relay config mostrar: sin cwd ({e})");
                return 1;
            }
        },
    };
    let config = match relay_config::leer(&base) {
        Ok(config) => config,
        Err(e) => {
            eprintln!("relay config mostrar: {e}");
            return 1;
        }
    };
    match config.a_json() {
        Ok(texto) => println!("{texto}"),
        Err(e) => {
            eprintln!("relay config mostrar: {e}");
            return 1;
        }
    }
    0
}
