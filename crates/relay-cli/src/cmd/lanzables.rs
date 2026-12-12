//! `relay lanzables` (RUST-52): launchables as a native query.
//!
//! `relay lanzables --json [--gestion DIR] [--casa DIR] [--memo-dir DIR]`
//! gathers the gestion projection and prints `{"filas": [...]}` with the
//! shape of `board/launchable.py::lanzables`.
//!
//! Defaults mirror the Python entry (`relay.py` + `launchable`): the gestion
//! resolves from `--gestion`, `AGENT_RELAY_GESTION` or the cwd; the casa from
//! `--casa`, `AGENT_RELAY_DIR` or `~/.agent-relay`; the demand memo from the
//! system temp dir. The clock is UTC wall time (`Sistema::ahora`), with the
//! documented gap for `hora:` conditions on non-UTC machines.

use crate::args::tomar;
use relay_core::entorno::{Entorno, Reloj, Sistema};
use relay_engine::lanzables::minutos_de_instante;
use serde_json::Value;
use std::path::{Path, PathBuf};

fn uso() -> i32 {
    eprintln!("uso: relay lanzables --json [--gestion DIR] [--casa DIR] [--memo-dir DIR]");
    2
}

/// Gestion to gather: flag, environment, then the cwd (never the binary dir).
fn gestion_arg(args: &[String]) -> PathBuf {
    if let Some(gestion) = tomar(args, "--gestion") {
        return PathBuf::from(gestion);
    }
    let sistema = Sistema;
    if let Some(gestion) = sistema.var("AGENT_RELAY_GESTION") {
        if !gestion.trim().is_empty() {
            return PathBuf::from(gestion);
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

/// Machine registry dir: flag, environment, then `~/.agent-relay`.
pub fn casa_de(args: &[String]) -> PathBuf {
    if let Some(casa) = tomar(args, "--casa") {
        return PathBuf::from(casa);
    }
    if let Some(dir) = Sistema.var("AGENT_RELAY_DIR") {
        return PathBuf::from(dir);
    }
    let home = Sistema.var("HOME").unwrap_or_default();
    Path::new(&home).join(".agent-relay")
}

/// Demand-memo dir of the sweep: flag, then the system temp dir.
pub fn memo_de(args: &[String]) -> PathBuf {
    if let Some(dir) = tomar(args, "--memo-dir") {
        return PathBuf::from(dir);
    }
    std::env::temp_dir().join("agent-relay-demanda-memo")
}

/// Local minutes since midnight from the wall clock (UTC natively).
fn ahora_min() -> Option<u32> {
    minutos_de_instante(Sistema.ahora().as_str())
}

/// Epoch seconds for the demand-memo freshness (edge clock, like motor).
fn ahora_epoch() -> Option<f64> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .ok()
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
    match filas(&gestion_arg(args), &casa_de(args), &memo_de(args)) {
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

/// The launch query over a gestion: `{"filas": [...]}` (also `relay mandate next`).
pub fn filas(gestion: &Path, casa: &Path, memo: &Path) -> Result<Value, String> {
    let entrada = relay_engine::proyeccion::Entrada {
        gestion,
        casa: Some(casa),
        ahora_min: ahora_min(),
        ahora_epoch: ahora_epoch(),
        memo_dir: memo,
        registros_linea: None,
        estados: None,
    };
    let filas = relay_engine::proyeccion::lanzables(&entrada);
    Ok(serde_json::json!({"filas": filas}))
}
