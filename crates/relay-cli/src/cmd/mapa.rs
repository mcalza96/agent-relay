//! `relay mapa consulta|racha|preparar` (MAPA-EXPLORACION,
//! MAPA-PREPARAR): the exploration map
//! the shell guard asks for when a dev explores blind, and the
//! on-demand initialization of the project's map tools.
//!
//! * `consulta <worktree> --q "<texto>"` runs `[mapa] consulta` of that
//!   worktree's project config (placeholders `{q}`, `{worktree}`), cuts
//!   the output to `max_chars` and prints it.
//! * `racha <sesion> --herramienta <read|grep|glob|shell-lectura|edit>
//!   --objetivo "<ruta o patrón>"` keeps the per-session read streak in
//!   the core store: an edit resets it, and the read that reaches
//!   `[mapa] racha` (default 6) without an edit prints the `consulta`
//!   for the streak's objectives — once per streak.
//!
//! Fail-open by design: no config, a failing or missing command, a
//! timeout or bad usage all print nothing and exit 0, so the guard
//! never blocks or delays a read over a map. The streak store lives in
//! `AGENT_RELAY_MAPA_DIR` when set, else `~/.agent-relay/mapa-racha`.

use std::path::PathBuf;
use std::time::Instant;

use crate::args::tomar_o_igual as valor;

/// `relay mapa consulta|racha|preparar ...`: always 0 (fail-open, see above).
pub fn run(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("consulta") => consulta(&args[1..]),
        Some("racha") => racha(&args[1..]),
        Some("preparar") => preparar(&args[1..]),
        _ => 0,
    }
}

/// Run `[mapa] preparar` for `proyecto` now (MAPA-PREPARAR), printing
/// one line per attempted entry. Shared by `relay mapa preparar`,
/// `relay generar` (at the end) — the motor tick uses the hourly
/// [`relay_engine::mapa::preparar_si_toca`] directly. Always settles:
/// a missing program or a failed command only narrows the line to
/// its motive, never the exit code.
pub(crate) fn preparar_proyecto(proyecto: &std::path::Path) {
    let cfg = config_mapa(proyecto);
    let dir = dir_estado();
    for r in relay_engine::mapa::preparar(cfg.as_ref(), proyecto, &dir) {
        match &r.motivo {
            None => println!(
                "mapa-preparar listo={} proveedor={} ms={}",
                r.listo, r.proveedor, r.ms
            ),
            Some(motivo) => println!(
                "Mapa: {} falta ({motivo}) proveedor={} ms={}",
                r.listo, r.proveedor, r.ms
            ),
        }
    }
}

fn preparar(args: &[String]) -> i32 {
    let proyecto = args
        .iter()
        .find(|a| !a.starts_with('-'))
        .map_or_else(|| std::path::PathBuf::from("."), std::path::PathBuf::from);
    preparar_proyecto(&proyecto);
    0
}

/// `[mapa]` of the project at `raiz`; `None` (no config, broken config,
/// no table) is the fail-open path, never an error.
fn config_mapa(raiz: &std::path::Path) -> Option<relay_config::proyecto::MapaCfg> {
    relay_config::proyecto::leer(raiz).ok().and_then(|c| c.mapa)
}

fn consulta(args: &[String]) -> i32 {
    let Some(worktree) = args.iter().find(|a| !a.starts_with('-')).cloned() else {
        return 0;
    };
    let Some(q) = valor(args, "--q") else {
        return 0;
    };
    let cfg = config_mapa(std::path::Path::new(&worktree));
    if let Some(texto) = relay_engine::mapa::consultar(cfg.as_ref(), &q, &worktree) {
        println!("{texto}");
    }
    0
}

/// State directory of the streaks: `AGENT_RELAY_MAPA_DIR` wins (the
/// tests pin it), else `~/.agent-relay/mapa-racha`, else the temp dir.
pub(crate) fn dir_estado() -> PathBuf {
    if let Ok(dir) = std::env::var("AGENT_RELAY_MAPA_DIR") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    if let Some(home) = relay_core::entorno::casa() {
        return home.join(".agent-relay").join("mapa-racha");
    }
    std::env::temp_dir().join("agent-relay-mapa-racha")
}

fn racha(args: &[String]) -> i32 {
    let Some(sesion) = args.iter().find(|a| !a.starts_with('-')).cloned() else {
        return 0;
    };
    let herramienta = valor(args, "--herramienta").unwrap_or_default();
    let objetivo = valor(args, "--objetivo").unwrap_or_default();
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let cfg = config_mapa(&cwd);
    let dir = dir_estado();
    let estado = relay_engine::mapa::leer_estado(&dir, &sesion);
    let (nuevo, dispara) = relay_engine::mapa::siguiente(
        &estado,
        &herramienta,
        &objetivo,
        relay_engine::mapa::umbral(cfg.as_ref()),
    );
    relay_engine::mapa::guardar_estado(&dir, &sesion, &nuevo);
    if dispara {
        let inicio = Instant::now();
        let q = nuevo.objetivos.join(" ");
        let worktree = cwd.to_string_lossy().into_owned();
        if let Some(texto) = relay_engine::mapa::consultar(cfg.as_ref(), &q, &worktree) {
            relay_engine::mapa::registrar_evento(
                &dir,
                &sesion,
                nuevo.lecturas,
                texto.chars().count(),
                inicio.elapsed().as_millis(),
            );
            println!("{texto}");
        }
    }
    0
}
