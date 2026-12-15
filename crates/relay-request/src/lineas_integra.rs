//! The git half of integrating a delivery into its line, and of taking it
//! back out (LINEA-REVERT).
//!
//! Port of `worktree.lines.integrate` (merge and resume) and
//! `revertir_integra` (RUST-66 tramo 3d). Checking the receipt, projecting
//! `linea_integrada`, registering the line's PR and the `[bloqueo]` notice
//! stay in Python until close.py and register move (MD-4 step 2): they call
//! [`integrar`] and [`revertir_integra`], which return the new head or the
//! files that stopped a revert.

#![forbid(unsafe_code)]

use std::path::Path;

use relay_git::{Git, GitCli};
use serde_json::{json, Value};

use crate::lineas::{destino, leer, registro_activo, GitCliLinea};
use crate::lineas_cierre::pendientes;
use crate::lineas_sync::en_linea;

/// Requests a line integrates before its PR must open (`records.TOPE_LINEA`).
pub const TOPE_LINEA: usize = 5;

fn correr(dir: &Path, args: &[&str]) -> Result<String, String> {
    GitCli
        .correr(dir, args)
        .map(|s| s.trim().to_string())
        .map_err(|e| e.to_string())
}

fn texto<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

/// Where a request stands in its line: the first own commit from HEAD.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Aplicado {
    /// No commit names the request.
    Fuera,
    /// Its last own commit is a revert: restoring means reverting it.
    Restaurar(String),
    /// Its last own commit integrates it: taking it out means reverting it.
    Sacar(String),
}

/// `_aplicado_en_linea`.
pub fn aplicado(dir: &Path, id: &str) -> Result<Aplicado, String> {
    let marca = format!("({id})");
    for fila in correr(dir, &["log", "--format=%H %s", "HEAD"])?.lines() {
        let (sha, asunto) = fila.split_once(' ').unwrap_or((fila, ""));
        if !asunto.contains(&marca) {
            continue;
        }
        if asunto.starts_with("Revierte integra ") {
            return Ok(Aplicado::Restaurar(sha.to_string()));
        }
        if asunto.starts_with("Integra ") || asunto.starts_with("Reintegra ") {
            return Ok(Aplicado::Sacar(sha.to_string()));
        }
    }
    Ok(Aplicado::Fuera)
}

/// A revert either lands (new head) or stops on these files, already aborted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Revert {
    Hecho(String),
    Conflicto(Vec<String>),
}

/// `_revertir_commit`: `git revert` (`-m 1` for a merge) with `asunto` as the
/// subject. A conflict aborts and checks HEAD did not move.
pub fn revertir_commit(dir: &Path, objetivo: &str, asunto: &str) -> Result<Revert, String> {
    let head = correr(dir, &["rev-parse", "HEAD"])?;
    let padres = correr(dir, &["rev-list", "--parents", "-n", "1", objetivo])?;
    let mut args = vec!["revert"];
    if padres.split_whitespace().count() > 2 {
        args.extend(["-m", "1"]);
    }
    args.extend(["--no-edit", objetivo]);
    let hecho = relay_core::entorno::entorno_git()
        .arg("-C")
        .arg(dir)
        .args(&args)
        .output()
        .map_err(|e| e.to_string())?;
    if !hecho.status.success() {
        let culpables: Vec<String> = correr(dir, &["diff", "--name-only", "--diff-filter=U"])?
            .lines()
            .map(str::to_string)
            .collect();
        let _ = relay_core::entorno::entorno_git()
            .arg("-C")
            .arg(dir)
            .args(["revert", "--abort"])
            .output();
        if correr(dir, &["rev-parse", "HEAD"])? != head {
            return Err(
                "el abort del revert dejó la línea en un estado distinto; requiere revisión"
                    .to_string(),
            );
        }
        return Ok(Revert::Conflicto(culpables));
    }
    correr(
        dir,
        &[
            "commit",
            "--amend",
            "-m",
            asunto,
            "-m",
            &format!("Revierte {objetivo}."),
        ],
    )?;
    Ok(Revert::Hecho(correr(dir, &["rev-parse", "HEAD"])?))
}

fn resultado(head: &str, accion: &str, revert: Revert) -> Value {
    match revert {
        Revert::Hecho(nuevo) => json!({"head": nuevo, "accion": accion}),
        Revert::Conflicto(archivos) => json!({"head": head, "conflicto": archivos}),
    }
}

/// The merge half of `integrate`: brings `tip` (the delivery's commit) into
/// the line with `merge --no-ff`, or, when the tip is already there but its
/// integra was reverted, restores it by reverting the revert.
///
/// Returns `{head, accion}` (`integrado`, `reintegrado` or `ya`), or
/// `{head, conflicto: [files]}` when the restoring revert stopped (aborted,
/// line intact: the caller tells the PM).
pub fn integrar(
    root: &Path,
    nombre: &str,
    id: &str,
    ticket: &str,
    tip: &str,
) -> Result<Value, String> {
    let ln = destino(root, nombre)
        .ok_or_else(|| format!("la línea {nombre} ya no tiene worktree: no se integra"))?;
    let dir = Path::new(texto(&ln, "directory"));
    let rama = texto(&ln, "branch");
    let ticket = if ticket.is_empty() { id } else { ticket };
    let head = correr(dir, &["rev-parse", "HEAD"])?;
    if !relay_git::ancestro_cli(dir, tip, &head)? {
        en_linea(&ln)?;
        let ocupados = pendientes(root, nombre)
            .iter()
            .filter(|d| d.get("linea_integrada").is_some_and(|v| !v.is_null()))
            .count();
        if ocupados >= TOPE_LINEA {
            return Err(format!(
                "la línea {nombre} llegó al tope de {TOPE_LINEA} pedidos: abre su PR, \
                 mérgealo y ciérrala con cerrar --linea antes de integrar más"
            ));
        }
        let mensaje = format!("Integra {ticket} ({id}) en {rama}");
        let hecho = relay_core::entorno::entorno_git()
            .arg("-C")
            .arg(dir)
            .args(["merge", "--no-ff", "-m", &mensaje, tip])
            .output()
            .map_err(|e| e.to_string())?;
        if !hecho.status.success() {
            return Err(format!(
                "conflicto al integrar en {rama}: resuélvelo en {}, haz git add y git commit, \
                 y repite integrar",
                dir.display()
            ));
        }
        return Ok(json!({"head": correr(dir, &["rev-parse", "HEAD"])?, "accion": "integrado"}));
    }
    // Resuming after a pause: the integra was reverted but the tip is still an
    // ancestor, so a merge would be a no-op and leave the content out.
    if let Aplicado::Restaurar(objetivo) = aplicado(dir, id)? {
        let head = en_linea(&ln)?;
        let asunto = format!("Reintegra {ticket} ({id}) en {rama}");
        return Ok(resultado(
            &head,
            "reintegrado",
            revertir_commit(dir, &objetivo, &asunto)?,
        ));
    }
    Ok(json!({"head": head, "accion": "ya"}))
}

/// `revertir_integra` (LINEA-REVERT chokepoint): reverts the request's own
/// integra in its line. Idempotent: with no active line or no own integra
/// it returns `{head: null}`; an integra already reverted returns that revert.
pub fn revertir_integra(
    root: &Path,
    nombre: &str,
    id: &str,
    ticket: &str,
    motivo: &str,
) -> Result<Value, String> {
    if nombre.is_empty() {
        return Ok(json!({"head": null}));
    }
    let Ok(ln) = leer(root, nombre) else {
        return Ok(json!({"head": null}));
    };
    if !registro_activo(&ln, &GitCliLinea) {
        return Ok(json!({"head": null}));
    }
    let head = en_linea(&ln)?;
    let dir = Path::new(texto(&ln, "directory"));
    match aplicado(dir, id)? {
        Aplicado::Fuera => Ok(json!({"head": null})),
        Aplicado::Restaurar(revert) => Ok(json!({"head": revert, "accion": "ya"})),
        Aplicado::Sacar(objetivo) => {
            let ticket = if ticket.is_empty() { id } else { ticket };
            let asunto = format!("Revierte integra {ticket} ({id}): {motivo}");
            Ok(resultado(
                &head,
                "revertido",
                revertir_commit(dir, &objetivo, &asunto)?,
            ))
        }
    }
}
