//! Atomic STATUS writes: directory lock, re-read, temp file, rename.
//!
//! Ports `board/status.py::_escribir_atomico`, `_escribir_celdas`,
//! `_escribir_celda`, `_escribir_columna`, `_escribir_depende` and
//! `archivar_filas`. One `antes` and one rename per file: foreign rows copy
//! untouched and any concurrent move is found under the lock.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use thiserror::Error;

use crate::filas::celdas;

/// Atomic-write failures, mirroring the `"cambio"`/`"error"` verdicts.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum EscribirError {
    /// Another process moved the file (`"cambio"`): retry from zero.
    #[error("cambio: otro proceso movio {0}")]
    Cambio(String),
    /// The file cannot be read or replaced (`"error"`).
    #[error("error: no se pudo escribir {0}")]
    Error(String),
}

/// Re-read under the directory lock: `Ok(())`, or the concurrent verdict.
///
/// The directory is a stable inode (STATUS is replaced, never edited), so
/// the lock covers the re-read and the rename between processes too. The
/// temp file is unique per call: two threads never step on each other.
pub fn escribir_atomico(ruta: &Path, antes: &str, lineas: &[String]) -> Result<(), EscribirError> {
    let directorio = ruta.parent().unwrap_or_else(|| Path::new("."));
    let candado = std::fs::File::open(directorio)
        .map_err(|_| EscribirError::Error(ruta.display().to_string()))?;
    <std::fs::File as fs4::FileExt>::lock(&candado)
        .map_err(|_| EscribirError::Error(ruta.display().to_string()))?;
    let resultado = escribir_bajo_candado(ruta, antes, lineas);
    let _ = <std::fs::File as fs4::FileExt>::unlock(&candado);
    resultado
}

fn escribir_bajo_candado(ruta: &Path, antes: &str, lineas: &[String]) -> Result<(), EscribirError> {
    let actual = std::fs::read_to_string(ruta)
        .map_err(|_| EscribirError::Error(ruta.display().to_string()))?;
    if actual != antes {
        return Err(EscribirError::Cambio(ruta.display().to_string()));
    }
    let directorio = ruta.parent().unwrap_or_else(|| Path::new("."));
    let mut tmp = tempfile::NamedTempFile::new_in(directorio)
        .map_err(|_| EscribirError::Error(ruta.display().to_string()))?;
    use std::io::Write;
    tmp.write_all(lineas.join("\n").as_bytes())
        .map_err(|_| EscribirError::Error(ruta.display().to_string()))?;
    tmp.flush()
        .map_err(|_| EscribirError::Error(ruta.display().to_string()))?;
    if let Ok(origen) = std::fs::metadata(ruta) {
        let _ = std::fs::set_permissions(tmp.path(), origen.permissions());
    }
    let _ = tmp.path().metadata().map(|m| m.permissions().mode());
    std::fs::rename(tmp.path(), ruta)
        .map_err(|_| EscribirError::Error(ruta.display().to_string()))?;
    std::mem::forget(tmp);
    Ok(())
}

/// Write State and Updated of several rows with one atomic re-read.
///
/// A duplicate row is `"cambio"`; a missing ticket is `"cambio"`.
pub fn escribir_celdas(
    ruta: &Path,
    por_ticket: &[(String, String, String)],
) -> Result<(), EscribirError> {
    let antes = std::fs::read_to_string(ruta)
        .map_err(|_| EscribirError::Error(ruta.display().to_string()))?;
    let lineas: Vec<String> = antes.split('\n').map(str::to_string).collect();
    let mut indices: Vec<(String, usize)> = Vec::new();
    for (i, linea) in lineas.iter().enumerate() {
        let Some(cs) = celdas(linea) else { continue };
        if cs.len() < 4 {
            continue;
        }
        for (ticket, _, _) in por_ticket {
            if &cs[0] == ticket || cs[0].starts_with(&format!("{ticket} ")) {
                if indices.iter().any(|(t, _)| t == ticket) {
                    return Err(EscribirError::Cambio(ruta.display().to_string()));
                }
                indices.push((ticket.clone(), i));
            }
        }
    }
    if indices.len() != por_ticket.len() {
        return Err(EscribirError::Cambio(ruta.display().to_string()));
    }
    let mut nuevas = lineas.clone();
    for (ticket, texto, actualizado) in por_ticket {
        let i = indices
            .iter()
            .find(|(t, _)| t == ticket)
            .map_or(0, |(_, i)| *i);
        let Some(mut cs) = celdas(&nuevas[i]) else {
            return Err(EscribirError::Cambio(ruta.display().to_string()));
        };
        while cs.len() < 4 {
            cs.push(String::new());
        }
        cs[3] = texto.clone();
        if cs.len() > 6 {
            cs[6] = actualizado.clone();
        }
        nuevas[i] = format!("| {} |", cs.join(" | "));
    }
    escribir_atomico(ruta, &antes, &nuevas)
}

/// Write State (and Updated) of ONE row, with atomic re-read.
pub fn escribir_celda(
    ruta: &Path,
    ticket: &str,
    texto: &str,
    actualizado: &str,
) -> Result<(), EscribirError> {
    escribir_celdas(
        ruta,
        &[(
            ticket.to_string(),
            texto.to_string(),
            actualizado.to_string(),
        )],
    )
}

/// Replace only cell `n` (0 = Ticket) of the ticket's row.
pub fn escribir_columna(
    ruta: &Path,
    ticket: &str,
    n: usize,
    valor: &str,
) -> Result<(), EscribirError> {
    let antes = std::fs::read_to_string(ruta)
        .map_err(|_| EscribirError::Error(ruta.display().to_string()))?;
    let lineas: Vec<String> = antes.split('\n').map(str::to_string).collect();
    let idx: Vec<usize> = lineas
        .iter()
        .enumerate()
        .filter(|(_, ln)| {
            celdas(ln).is_some_and(|c| {
                c.len() >= 4 && (c[0] == ticket || c[0].starts_with(&format!("{ticket} ")))
            })
        })
        .map(|(i, _)| i)
        .collect();
    if idx.len() != 1 {
        return Err(EscribirError::Cambio(ruta.display().to_string()));
    }
    let tubos: Vec<usize> = lineas[idx[0]].match_indices('|').map(|(i, _)| i).collect();
    if tubos.len() < n + 2 {
        return Err(EscribirError::Cambio(ruta.display().to_string()));
    }
    let (ini, fin) = (tubos[n] + 1, tubos[n + 1]);
    let fila = &lineas[idx[0]];
    let vieja = fila.get(ini..fin).unwrap_or("");
    let izq = vieja.len() - vieja.trim_start().len();
    let der = vieja.len() - vieja.trim_end().len();
    let mut nuevas = lineas.clone();
    let orig = lineas[idx[0]].clone();
    // Rebuild keeping the exact paddings outside the cell.
    nuevas[idx[0]] = format!("{}{}{}", &orig[..ini + izq], valor, &orig[fin - der..]);
    escribir_atomico(ruta, &antes, &nuevas)
}

/// Replace a STATUS with the same lock as `marcar`/`alta` (PODA-LANZAR).
pub fn archivar_filas(ruta: &Path, lineas: &[String]) -> Result<(), EscribirError> {
    let antes = std::fs::read_to_string(ruta)
        .map_err(|_| EscribirError::Error(ruta.display().to_string()))?;
    escribir_atomico(ruta, &antes, lineas)
}
