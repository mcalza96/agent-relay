//! Focus anchor pieces for `relay ancla` (RUST-ANCLA).
//!
//! Only the pure text helpers remain here: headers and the anchor lines
//! above `## Archived`. Path resolution lives in `super::ancla_ruta`,
//! re-exported here so `relay-cli` keeps a single import path. There is
//! no line level: nothing reads `focus/lines/` to build an anchor.
//!
//! Byte parity notes: `str.strip("|")` is `trim_matches('|')`; Python
//! `len(s)` on a row is chars; `{x!r}` renders single-quoted.

pub use super::ancla_ruta::{
    absoluta, buzon_po, focus_dir, leer, norma, raiz_gestion, raiz_pendientes, raiz_roles, Error,
    PROJECT,
};
use super::focus::es_fin_ancla;

/// Value of a `**Name:** value` line, or `None` (`board/focus.py::header`).
#[must_use]
pub fn encabezado(texto: &str, nombre: &str) -> Option<String> {
    let marca = format!("**{nombre}:**");
    for linea in texto.lines() {
        if let Some(resto) = linea.strip_prefix(&marca) {
            return Some(resto.trim().to_string());
        }
    }
    None
}

/// `**State:**` value, or `None`.
#[must_use]
pub fn estado(texto: &str) -> Option<String> {
    encabezado(texto, "State")
}

/// Every line above `## Archived` (`board/focus.py::anchor_lines`).
#[must_use]
pub fn lineas_ancla(texto: &str) -> Vec<&str> {
    let lineas: Vec<&str> = texto.lines().collect();
    let fin = lineas
        .iter()
        .position(|l| es_fin_ancla(l))
        .unwrap_or(lineas.len());
    lineas[..fin].to_vec()
}
