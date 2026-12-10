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

/// `relay config --payload-json {"op":"board_gate.valores","proyecto":...}`
/// (RUST-93B4): po, buzones, espera y tope que gate leía de `core.roles` /
/// `core.thresholds`. La decisión vive en `relay-board::identidad`; aquí solo
/// se compone el JSON. Con config rota responde `{"error", "mensaje"}` y 0
/// (el llamador Python degrada a `ValueError`, como `gate_cola.encolar`).
pub fn puente(args: &[String]) -> i32 {
    let Some(indice) = args.iter().position(|a| a == "--payload-json") else {
        eprintln!("uso: relay config --payload-json {{\"op\":\"board_gate.valores\", ...}}");
        return 2;
    };
    let payload: serde_json::Value = match args
        .get(indice + 1)
        .and_then(|crudo| serde_json::from_str(crudo).ok())
    {
        Some(valor) => valor,
        None => {
            eprintln!("relay config: --payload-json no es JSON");
            return 2;
        }
    };
    if payload.get("op").and_then(|v| v.as_str()) != Some("board_gate.valores") {
        if payload.get("op").and_then(|v| v.as_str()) == Some("roles.valores") {
            return valores(&payload);
        }
        eprintln!("uso: relay config --payload-json {{\"op\":\"board_gate.valores\", ...}}");
        return 2;
    }
    let base = match payload.get("proyecto").and_then(|v| v.as_str()) {
        Some(p) => PathBuf::from(p),
        None => match std::env::current_dir() {
            Ok(dir) => dir,
            Err(e) => {
                eprintln!("relay config: sin cwd ({e})");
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

/// `relay config --payload-json {"op":"roles.valores","proyecto":...}`
/// (RUST-93B5-RESTO): po, técnica, roles por buzón y harness/modelo por rol
/// que `scripts/cli/relay.py` y el puerto leían de `core.roles`. La decisión
/// vive en `relay-board::identidad`; aquí solo se compone el JSON. Con config
/// rota responde `{"error", "mensaje"}` y 0 (el llamador Python degrada a
/// `ValueError`, como `gate_cola.encolar`).
pub fn valores(payload: &serde_json::Value) -> i32 {
    let base = match payload.get("proyecto").and_then(|v| v.as_str()) {
        Some(p) => PathBuf::from(p),
        None => match std::env::current_dir() {
            Ok(dir) => dir,
            Err(e) => {
                eprintln!("relay config: sin cwd ({e})");
                return 1;
            }
        },
    };
    let buzones: Vec<String> = payload
        .get("buzones")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let roles: Vec<String> = payload
        .get("roles")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    match relay_board::identidad::valores_roles_en(&base, &buzones, &roles) {
        Ok(v) => println!(
            "{}",
            serde_json::json!({
                "po": v.po,
                "tecnica": v.tecnica,
                "roles_de": v.roles_de,
                "harness": v.harness,
                "modelo": v.modelo,
                "es_pm": v.es_pm,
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
