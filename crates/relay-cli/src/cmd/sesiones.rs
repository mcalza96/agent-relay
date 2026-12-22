//! `relay sesiones`: the session registry, natively.
//!
//! `show` reads the projection.
#![forbid(unsafe_code)]

use relay_harness::sesiones;
use std::path::Path;

/// Own harness for the inbox: `[roles.dev]` of its gestion, fail-closed.
pub(crate) fn propio(root: &Path) -> Result<String, String> {
    let gestion = root
        .parent()
        .ok_or_else(|| "sin gestión sobre el buzón".to_string())?;
    let config =
        relay_config::leer(gestion).map_err(|e| format!("sin harness propio declarado ({e})"))?;
    relay_config::roles::harness(&config.roles_vigentes(), "dev")
        .map(str::to_string)
        .ok_or_else(|| "default dev harness not declared in the project config".to_string())
}

fn show(root: &Path) -> i32 {
    match sesiones::load(root) {
        Ok(records) => {
            println!(
                "{}",
                serde_json::to_string_pretty(&records).unwrap_or_else(|_| "{}".to_string())
            );
            0
        }
        Err(e) => crate::salida::falla("relay sesiones show", &e.to_string()),
    }
}

pub fn run(args: &[String]) -> i32 {
    const USO: &str = "uso: relay sesiones show <inbox> [--json]";
    let mut resto: Vec<&str> = args.iter().map(String::as_str).collect();
    resto.retain(|a| *a != "--json");
    // The positional inbox goes through the single chokepoint: a flag or
    // an id answers the exact usage (exit 2) and nothing is read under an
    // unchecked path.
    let root = match resto.as_slice() {
        ["show", root] | [root] => root,
        _ => {
            eprintln!("{USO}");
            return 2;
        }
    };
    match relay_core::inbox::require_inbox_arg(Some(root), USO) {
        Ok(resuelto) => show(&resuelto),
        Err(texto) => {
            eprintln!("{texto}");
            2
        }
    }
}

#[cfg(test)]
mod positional_guard {
    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn flag_or_id_as_inbox_answers_usage_and_creates_nothing() {
        for argv in [args(&["show", "--help"]), args(&["show", "G-1"])] {
            assert_eq!(super::run(&argv), 2);
        }
        assert!(
            !std::path::Path::new("--help").exists() && !std::path::Path::new("G-1").exists(),
            "a flag or an id as <inbox> must not create directories"
        );
    }
}
