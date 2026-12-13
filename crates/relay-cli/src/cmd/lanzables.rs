//! `relay lanzables`: launchables as a native query.
//!
//! `relay lanzables --json [--gestion DIR] [--casa DIR] [--memo-dir DIR]`
//! gathers the gestion projection and prints `{"filas": [...]}` with one
//! row per launchable ticket.
//!
//! Defaults: the gestion resolves from `--gestion`, `AGENT_RELAY_GESTION`
//! or the cwd; the casa from `--casa`, `AGENT_RELAY_DIR` or
//! `~/.agent-relay`; the demand memo from the system temp dir. The clock
//! is UTC wall time (`Sistema::ahora`), with the documented gap for
//! `hora:` conditions on non-UTC machines.

use crate::args::tomar;
use relay_core::entorno::{Entorno, Reloj, Sistema};
use relay_engine::lanzables::minutos_de_instante;
use serde_json::Value;
use std::path::{Path, PathBuf};

fn uso() -> i32 {
    eprintln!("uso: relay lanzables --json [--gestion DIR] [--casa DIR] [--memo-dir DIR]");
    2
}

/// Demand-memo dir of the sweep: flag, then the system temp dir.
pub fn memo_de(args: &[String]) -> PathBuf {
    if let Some(dir) = tomar(args, "--memo-dir") {
        return PathBuf::from(dir);
    }
    std::env::temp_dir().join("agent-relay-demanda-memo")
}

/// Runs the subcommand; returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    if !args.iter().any(|a| a == "--json") {
        return uso();
    }
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => i += 1,
            "--gestion" | "--casa" | "--memo-dir" => match args.get(i + 1) {
                Some(valor) if !valor.starts_with('-') => i += 2,
                _ => return uso(),
            },
            _ => return uso(),
        }
    }
    // Gestion to gather: flag, environment, then the cwd (never the
    // binary dir). Casa: flag, environment, then `~/.agent-relay`.
    let gestion = tomar(args, "--gestion")
        .map(PathBuf::from)
        .or_else(|| {
            Sistema
                .var("AGENT_RELAY_GESTION")
                .filter(|g| !g.trim().is_empty())
                .map(PathBuf::from)
        })
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let casa = tomar(args, "--casa")
        .map(PathBuf::from)
        .or_else(relay_core::entorno::agent_relay_dir)
        .unwrap_or_else(|| PathBuf::from(".agent-relay"));
    match filas(&gestion, &casa, &memo_de(args)) {
        Ok(respuesta) => match serde_json::to_string(&respuesta) {
            Ok(texto) => {
                println!("{texto}");
                0
            }
            Err(e) => {
                eprintln!("relay lanzables: no serializa ({e})");
                1
            }
        },
        Err(e) => {
            eprintln!("relay lanzables: {e}");
            1
        }
    }
}

/// The launch query over a gestion: `{"filas": [...]}`.
pub fn filas(gestion: &Path, casa: &Path, memo: &Path) -> Result<Value, String> {
    let entrada = relay_engine::proyeccion::Entrada {
        gestion,
        casa: Some(casa),
        ahora_min: minutos_de_instante(Sistema.ahora().as_str()),
        ahora_epoch: relay_core::entorno::epoch_now_opcional(),
        memo_dir: memo,
        registros_linea: None,
        estados: None,
    };
    let filas = relay_engine::proyeccion::lanzables(&entrada);
    Ok(serde_json::json!({"filas": filas}))
}
