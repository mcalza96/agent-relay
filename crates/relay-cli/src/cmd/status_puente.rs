//! Coarse board bridges behind `relay status --payload-json`.
//!
//! One JSON operation per Python one-liner (`filas`, `sincronizar`,
//! `frenar`...). Row commands run natively in [`super::status_native`].
#![forbid(unsafe_code)]

use relay_board::archivo;
use relay_board::status;
use relay_core::entorno::{Entorno, Reloj};
use relay_git::Git;
use serde_json::{json, Value};
use std::path::Path;

use super::status_eval;

/// Board files with their rows for `ticket` (`filas`).
pub fn filas(gestion: &Path, ticket: Option<&str>, archivo_nombre: &str) -> Value {
    let mut filas = Vec::new();
    let archivos: Vec<std::path::PathBuf> = archivo::tableros(gestion)
        .into_iter()
        .filter(|r| r.file_name().and_then(|n| n.to_str()) == Some(archivo_nombre))
        .collect();
    for ruta in archivos {
        let Ok(contenido) = archivo::leer(&ruta) else {
            continue;
        };
        for (indice, celdas) in archivo::filas_de(&contenido, ticket) {
            filas.push(json!([ruta.display().to_string(), indice, celdas]));
        }
    }
    json!({"filas": filas})
}

/// Rows of one ticket with their written state (`reportado`).
pub fn reportado(gestion: &Path, ticket: &str) -> Value {
    if ticket.is_empty() || ticket == "?" {
        return json!({"reportado": false});
    }
    let mut reportado = false;
    for ruta in archivo::tableros(gestion) {
        let Ok(contenido) = archivo::leer(&ruta) else {
            continue;
        };
        for (_, celdas) in archivo::filas_de(&contenido, Some(ticket)) {
            if status::estado_de(celdas.get(3).map(String::as_str).unwrap_or(""))
                == Some("reported".to_string())
            {
                reportado = true;
            }
        }
    }
    json!({"reportado": reportado})
}

/// `## Partes` of a ticket file (`partes`).
pub fn partes(gestion: &Path, ticket: &str) -> Value {
    let partes: Vec<Value> = relay_board::reunir::partes(gestion, ticket)
        .into_iter()
        .map(|(nombre, deps)| json!([nombre, deps]))
        .collect();
    json!({"partes": partes})
}

/// Delivery verdict against `origin/main` (`en_main`).
pub fn en_main(git: &impl Git, datos: &Value) -> Value {
    json!({"en_main": status_eval::en_main(git, datos, &mut status_eval::Ascendientes::new())})
}

/// Lagging rows, written and committed (`sincronizar`).
pub fn sincronizar(
    git: &impl Git,
    entorno: &impl Entorno,
    reloj: &impl Reloj,
    gestion: &Path,
    hoy: Option<&str>,
) -> anyhow::Result<Value> {
    let informes = super::status_sync::sincronizar(git, gestion, entorno, reloj, hoy)
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let (informes, escritos) = informes;
    Ok(json!({"informes": informes, "escritos": escritos}))
}

/// Replace a board file under the board lock (`archivar_filas`).
pub fn archivar_filas(ruta: &Path, lineas: &[String]) -> Value {
    let antes = match archivo::leer(ruta) {
        Ok(a) => a,
        Err(_) => return json!({"resultado": "error"}),
    };
    match archivo::guardar(ruta, &antes, lineas) {
        Ok(()) => json!({"resultado": "ok"}),
        Err(relay_board::status::Error::Cambio) => json!({"resultado": "cambio"}),
        Err(_) => json!({"resultado": "error"}),
    }
}
