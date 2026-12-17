//! `relay quien [cwd] [--sesion SID]`: session mailbox, natively.
//!
//! The Claude `buzon-relay` plugin resolves `{inbox, buzon}` through this
//! command, so the JSON shape is fixed (`buzon` is null when no mailbox
//! resolves). `Ok` prints the JSON and exits 0; an unresolvable session
//! exits 1; misuse exits 2. The mailbox comes from the registry rows,
//! `AGENT_RELAY_BUZON` or `.pm-sessions.json`, in that order.

use crate::args::tomar;
use relay_core::entorno::{Entorno, Sistema};
use serde_json::json;
use std::path::Path;

/// Git top level of `cwd`; `None` when it is not a repo checkout.
pub(crate) fn tope_git(cwd: &str) -> Option<String> {
    let salida = relay_core::entorno::entorno_git()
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
        return crate::salida::uso("uso: relay quien [cwd] [--sesion SID]");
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
        return crate::salida::falla(
            "relay quien",
            &format!("{cwd} no está en un repositorio con gestión"),
        );
    };
    let raiz = match super::verificar::raiz_gestion(sistema, Path::new(&tope)) {
        Ok(raiz) => raiz.join("inbox"),
        Err(motivo) => return crate::salida::falla("relay quien", &motivo),
    };
    if !raiz.is_dir() {
        return crate::salida::falla(
            "relay quien",
            &format!("no existe la carpeta de buzones {}", raiz.display()),
        );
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
