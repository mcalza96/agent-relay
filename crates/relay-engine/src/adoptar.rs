//! Adoption on restart: pid files only re-attach live sessions (RUST-51).
//!
//! The quota counts live handles, never pid files. When the engine restarts,
//! it scans its pid directory (`<sesion>.pid` files holding the pid as
//! text), keeps the live ones it does not already own, and launches nothing:
//! adopting never duplicates a session. Dead or zombie pids stay out.
#![forbid(unsafe_code)]

use std::collections::HashSet;
use std::path::Path;

use serde_json::{json, Value};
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

/// Bridge op `adoptar.filtrar`: same adoption over a JSON payload.
///
/// Expects `{candidatos: [{sesion, pid}], vivos: {pid: bool},
/// conocidos: [...]}` and answers `{adoptadas: [...]}`.
pub fn op_filtrar(payload: &Value) -> Result<Value, String> {
    let mut candidatos = Vec::new();
    if let Some(lista) = payload.get("candidatos").and_then(Value::as_array) {
        for item in lista {
            let sesion = item
                .get("sesion")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let pid = item.get("pid").and_then(Value::as_u64).unwrap_or(0) as u32;
            if !sesion.is_empty() && pid > 0 {
                candidatos.push(Candidato { sesion, pid });
            }
        }
    }
    let vivos: std::collections::HashMap<u32, bool> = payload
        .get("vivos")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| Some((k.parse::<u32>().ok()?, v.as_bool()?)))
                .collect()
        })
        .unwrap_or_default();
    let conocidos: Vec<String> = payload
        .get("conocidos")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let adoptadas = filtrar(
        &candidatos,
        &|pid| vivos.get(&pid).copied().unwrap_or(false),
        &conocidos,
    );
    Ok(json!({"adoptadas": adoptadas}))
}
