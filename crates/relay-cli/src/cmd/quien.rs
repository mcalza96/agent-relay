//! `relay quien [cwd] [--sesion SID]`: session mailbox, natively (RUST-94).
//!
//! Ports `cmd_quien` from the deleted `scripts/cli/relay.py`: the Claude
//! `buzon-relay` plugin resolves `{inbox, buzon}` through this command, so
//! it survives the cut with the same JSON shape (`buzon` is null when no
//! mailbox resolves). `Ok` prints the JSON and exits 0; an unresolvable
//! session exits 1; misuse exits 2.
//!
//! Intentional deviations from Python (listed in the R1 report):
//! - The mailbox comes from the registry rows, `AGENT_RELAY_BUZON` or
//!   `.pm-sessions.json`, in that order; the managed-mailbox veto
//!   (`despertar_nucleo.ficha`) lived in deleted Python and is skipped.

use relay_core::entorno::{Entorno, Sistema};
use serde_json::json;
use std::path::Path;

fn uso() -> i32 {
    eprintln!("uso: relay quien [cwd] [--sesion SID]");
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

/// Git top level of `cwd`; `None` when it is not a repo checkout.
fn tope_git(cwd: &str) -> Option<String> {
    let salida = std::process::Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .ok()?;
    if !salida.status.success() {
        return None;
    }
    let tope = String::from_utf8(salida.stdout).ok()?.trim().to_string();
    if tope.is_empty() {
        return None;
    }
    Some(tope)
}

/// Gate over `args`; `sistema` is injected for tests.
pub fn ejecutar(args: &[String], sistema: &impl Entorno) -> i32 {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        return uso();
    }
    let cwd = args
        .first()
        .filter(|a| !a.starts_with('-'))
        .cloned()
        .or_else(|| sistema.var("PWD"))
        .unwrap_or_else(|| ".".to_string());
    let sesion = tomar(args, "--sesion")
        .or_else(|| sistema.var("AGENT_RELAY_SESION"))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let Some(tope) = tope_git(&cwd) else {
        eprintln!("relay quien: {cwd} no está en un repositorio con gestión");
        return 1;
    };
    let raiz = match super::verificar::raiz_gestion(sistema, Path::new(&tope)) {
        Ok(raiz) => raiz.join("inbox"),
        Err(motivo) => {
            eprintln!("relay quien: {motivo}");
            return 1;
        }
    };
    if !raiz.is_dir() {
        eprintln!(
            "relay quien: no existe la carpeta de buzones {}",
            raiz.display()
        );
        return 1;
    }
    let mut buzon = super::verificar::registrados(raiz.parent().unwrap_or(raiz.as_path()))
        .into_iter()
        .filter_map(|f| {
            if sesion
                .as_deref()
                .is_some_and(|s| f.sesion.as_deref() == Some(s))
            {
                f.buzon
            } else {
                None
            }
        })
        .next();
    if buzon.is_none() {
        buzon = sistema
            .var("AGENT_RELAY_BUZON")
            .map(|b| b.trim().to_string())
            .filter(|b| !b.is_empty());
    }
    if buzon.is_none() {
        if let Ok(mapa) = relay_engine::destinatario::registro(&raiz) {
            buzon = sesion.as_deref().and_then(|s| {
                mapa.iter()
                    .find(|(_, id)| id == &s)
                    .map(|(buzon, _)| buzon.clone())
            });
        }
    }
    println!(
        "{}",
        json!({"inbox": raiz.to_string_lossy(), "buzon": buzon})
    );
    0
}

/// CLI entry: the real environment.
pub fn run(args: &[String]) -> i32 {
    ejecutar(args, &Sistema)
}
