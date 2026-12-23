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
    if let Some(aviso) = relay_config::retired_notice(&base) {
        eprintln!("{aviso}");
    }
    match config.a_json() {
        Ok(texto) => println!("{texto}"),
        Err(e) => {
            eprintln!("relay config show: {e}");
            return 1;
        }
    }
    0
}

/// `relay config gate-values [--json] [proyecto]` (RUST-93B4, named
/// subcommand since PY-RESIDUO-PUENTE): po, buzones, espera y tope that
/// the gate reads; the decision lives in `relay-board::identidad`. With a
/// broken config it prints `{"error", "mensaje"}` and exits 0 (the JS
/// caller degrades fail-closed, like the old bridge).
pub fn gate_values(args: &[String]) -> i32 {
    let mut proyecto: Option<&str> = None;
    for arg in args {
        if arg == "--json" {
            continue;
        } else if arg.starts_with('-') || proyecto.is_some() {
            eprintln!("usage: relay config gate-values [--json] [project]");
            return 2;
        } else {
            proyecto = Some(arg);
        }
    }
    let base = match &proyecto {
        Some(p) if !p.is_empty() => PathBuf::from(p),
        _ => match std::env::current_dir() {
            Ok(dir) => dir,
            Err(e) => {
                eprintln!("relay config gate-values: no working directory ({e})");
                return 1;
            }
        },
    };
    match relay_board::identidad::valores_en(&base) {
        Ok(v) => println!(
            "{}",
            serde_json::json!({
                "po": v.po,
                "buzones": v.buzones,
                "po_espera_min": v.po_espera_min,
                "pendientes_tope_s": v.pendientes_tope_s,
            })
        ),
        Err(e) => println!(
            "{}",
            serde_json::json!({"error": "Config", "mensaje": e.to_string()})
        ),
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

/// `relay config cache-arbol [--aplicar] <proyecto> [arbol]`: whether the
/// tree (default: the project's checkout) compiles through the project's
/// `[resources.cache]`, and with `--aplicar` adds the missing keys.
/// 0 when active or not applicable (or applied), 1 when keys are missing.
pub fn cache_arbol(args: &[String]) -> i32 {
    use relay_config::cache_arbol::{asegurar_proyecto, Estado};
    let aplicar = args.iter().any(|a| a == "--aplicar");
    let pos: Vec<&String> = args.iter().filter(|a| !a.starts_with('-')).collect();
    let (Some(proyecto), true) = (pos.first(), pos.len() <= 2) else {
        eprintln!("usage: relay config cache-arbol [--aplicar] <project> [tree]");
        return 2;
    };
    let arbol = pos.get(1).unwrap_or(proyecto);
    match asegurar_proyecto(
        std::path::Path::new(proyecto),
        std::path::Path::new(arbol),
        aplicar,
    ) {
        Ok(Estado::NoAplica) => {
            println!("cache: n/a (no known toolchain in the tree, or no [resources.cache])");
            0
        }
        Ok(Estado::Activa) => {
            println!("cache: active");
            0
        }
        Ok(Estado::Faltaban(claves)) if aplicar => {
            println!("cache: applied ({})", claves.join(", "));
            0
        }
        Ok(Estado::Faltaban(claves)) => {
            println!(
                "cache: missing {} (run: relay config cache-arbol --aplicar {proyecto} {arbol})",
                claves.join(", ")
            );
            1
        }
        Err(e) => {
            eprintln!("relay config cache-arbol: {e}");
            1
        }
    }
}
