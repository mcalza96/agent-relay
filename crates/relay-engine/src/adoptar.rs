//! Adoption on restart: pid files only re-attach live sessions (RUST-51).
//!
//! The quota counts live handles, never pid files. When the engine restarts,
//! it scans its pid directory (`<sesion>.pid` files holding the pid as
//! text), keeps the live ones it does not already own, and launches nothing:
//! adopting never duplicates a session. Dead or zombie pids stay out.
#![forbid(unsafe_code)]

use std::collections::HashSet;
use std::path::Path;

use thiserror::Error;

/// What can go wrong while reading the pid directory.
#[derive(Debug, Error)]
pub enum ErrorAdopcion {
    /// The pid directory cannot be listed.
    #[error("no se lee el directorio de pids ({0})")]
    Directorio(String),
}

/// A restart candidate read from `<sesion>.pid`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidato {
    /// Session id (the file stem).
    pub sesion: String,
    /// Pid the file holds.
    pub pid: u32,
}

/// Reads `<sesion>.pid` files from `dir`; a file whose content is not a pid
/// is skipped, never fatal.
pub fn leer_candidatos(dir: &Path) -> Result<Vec<Candidato>, ErrorAdopcion> {
    let entradas = std::fs::read_dir(dir)
        .map_err(|e| ErrorAdopcion::Directorio(format!("{}: {e}", dir.display())))?;
    let mut candidatos = Vec::new();
    for entrada in entradas.flatten() {
        let camino = entrada.path();
        if camino.extension().and_then(|e| e.to_str()) != Some("pid") {
            continue;
        }
        let Some(sesion) = camino
            .file_stem()
            .and_then(|s| s.to_str())
            .map(str::to_string)
        else {
            continue;
        };
        let Ok(texto) = std::fs::read_to_string(&camino) else {
            continue;
        };
        let Ok(pid) = texto.trim().parse::<u32>() else {
            continue;
        };
        candidatos.push(Candidato { sesion, pid });
    }
    candidatos.sort_by(|a, b| a.sesion.cmp(&b.sesion));
    Ok(candidatos)
}

/// Sessions to adopt: live pids the engine does not already own.
///
/// `viva` answers the liveness of one pid (the live engine kills with
/// signal 0 plus the zombie check; the double answers from its table).
/// `conocidos` holds the sessions already owned: adopting never duplicates,
/// and a dead or zombie pid never comes back.
pub fn filtrar(
    candidatos: &[Candidato],
    viva: &dyn Fn(u32) -> bool,
    conocidos: &[String],
) -> Vec<String> {
    let conocidos: HashSet<&str> = conocidos.iter().map(String::as_str).collect();
    let mut adoptadas = Vec::new();
    for candidato in candidatos {
        if conocidos.contains(candidato.sesion.as_str())
            || adoptadas.iter().any(|s| s == &candidato.sesion)
        {
            continue;
        }
        if viva(candidato.pid) {
            adoptadas.push(candidato.sesion.clone());
        }
    }
    adoptadas
}
