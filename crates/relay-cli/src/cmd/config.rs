//! `relay config show --json` (RUST-12): foto JSON de la config vigente.
//!
//! Igual al dict de `contrato.leer` con `[topes]` en valores efectivos
//! (defaults + declarado, aviso y caída al default ante lo inválido).

use std::path::PathBuf;

/// `relay config show [--json] [proyecto]`: 0 si imprime, 1 si falla.
pub fn mostrar(args: &[String]) -> i32 {
    let mut proyecto: Option<&str> = None;
    for arg in args {
        if arg == "--json" {
            continue;
        } else if arg.starts_with('-') || proyecto.is_some() {
            eprintln!("uso: relay config show [--json] [proyecto]");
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
                eprintln!("relay config show: sin cwd ({e})");
                return 1;
            }
        },
    };
    let config = match relay_config::leer(&base) {
        Ok(config) => config,
        Err(e) => {
            eprintln!("relay config show: {e}");
            return 1;
        }
    };
    match config.a_json() {
        Ok(texto) => println!("{texto}"),
        Err(e) => {
            eprintln!("relay config show: {e}");
            return 1;
        }
    }
    0
}

/// `relay config env-cache [--json] [proyecto]`: resolved `[resources.cache]`
/// env as `{"env": {...}, "warnings": [...]}`; 1 when the config won't read.
///
/// The dev spawn (`scripts/harness.py`) merges `env` into the child; the
/// resolution (expansion, `dir` creation, the `requires` fail-open) lives in
/// `relay-config`, so this command holds no logic.
pub fn env_cache(args: &[String]) -> i32 {
    let mut proyecto: Option<&str> = None;
    for arg in args {
        if arg == "--json" {
            continue;
        } else if arg.starts_with('-') || proyecto.is_some() {
            eprintln!("usage: relay config env-cache [--json] [project]");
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
                eprintln!("relay config env-cache: no working directory ({e})");
                return 1;
            }
        },
    };
    let config = match relay_config::leer(&base) {
        Ok(config) => config,
        Err(e) => {
            eprintln!("relay config env-cache: {e}");
            return 1;
        }
    };
    let (env, warnings) = relay_config::proyecto::cache_env(&config);
    for warning in &warnings {
        eprintln!("warning: {warning}");
    }
    let salida = serde_json::json!({"env": env, "warnings": warnings});
    match serde_json::to_string(&salida) {
        Ok(texto) => println!("{texto}"),
        Err(e) => {
            eprintln!("relay config env-cache: cannot serialize ({e})");
            return 1;
        }
    }
    0
}
