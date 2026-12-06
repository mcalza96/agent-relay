//! `relay lanzables` (RUST-52): launchables as a native query.
//!
//! `relay lanzables --json [--gestion DIR] [--casa DIR] [--memo-dir DIR]`
//! gathers the gestion projection and prints `{"filas": [...]}` with the
//! shape of `board/launchable.py::lanzables`. `--payload-json` serves the
//! Python bridges (same decoder as `motor --payload-json`).
//!
//! Defaults mirror the Python entry (`relay.py` + `launchable`): the gestion
//! resolves from `--gestion`, `AGENT_RELAY_GESTION` or the cwd; the casa from
//! `--casa`, `AGENT_RELAY_DIR` or `~/.agent-relay`; the demand memo from the
//! system temp dir. The clock is UTC wall time (`Sistema::ahora`), with the
//! documented gap for `hora:` conditions on non-UTC machines.

use relay_core::entorno::{Entorno, Reloj, Sistema};
use relay_engine::lanzables::minutos_de_instante;
use serde_json::Value;
use std::path::{Path, PathBuf};

fn uso() -> i32 {
    eprintln!("uso: relay lanzables --json [--gestion DIR] [--casa DIR] [--memo-dir DIR]");
    2
}

fn tomar(args: &[String], flag: &str) -> Option<String> {
    let mut i = 0;
    while i + 1 < args.len() {
        if args[i] == flag {
            return Some(args[i + 1].clone());
        }
        i += 1;
    }
    None
}

/// Gestion to gather: flag, environment, then the cwd (never the binary dir).
fn gestion_de(args: &[String]) -> PathBuf {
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

/// Serves one Python bridge call; prints the JSON answer.
fn puente(args: &[String]) -> i32 {
    let Some(indice) = args.iter().position(|a| a == "--payload-json") else {
        eprintln!("uso: relay lanzables --payload-json {{\"op\":OP, ...}}");
        return 2;
    };
    let Some(crudo) = args.get(indice + 1) else {
        eprintln!("uso: relay lanzables --payload-json {{\"op\":OP, ...}}");
        return 2;
    };
    let payload: Value = match serde_json::from_str(crudo) {
        Ok(valor) => valor,
        Err(e) => {
            eprintln!("relay lanzables: --payload-json no es JSON ({e})");
            return 1;
        }
    };
    match relay_engine::puente::atender(&payload) {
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

/// Runs the subcommand; returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    if args.iter().any(|a| a == "--payload-json") {
        return puente(args);
    }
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
    match filas(&gestion_de(args), &casa_de(args), &memo_de(args)) {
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
    let mut carga = serde_json::json!({
        "op": "plan.lanzables",
        "gestion": gestion.to_string_lossy(),
        "casa": casa.to_string_lossy(),
        "memo_dir": memo.to_string_lossy(),
    });
    if let Some(min) = ahora_min() {
        carga["ahora_min"] = min.into();
    }
    if let Some(epoch) = ahora_epoch() {
        carga["ahora_epoch"] = epoch.into();
    }
    relay_engine::puente::atender(&carga).map_err(|e| e.to_string())
}
