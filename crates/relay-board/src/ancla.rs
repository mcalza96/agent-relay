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

/// The objective lines of a focus text: its `## Objective` section whole,
/// else its first blockquote, else its first prose paragraph (real epic
/// files carry the objective as a paragraph, with no section of their own).
/// Leading and trailing blank lines of the chosen block are dropped.
#[must_use]
pub fn lineas_objetivo(texto: &str) -> Vec<&str> {
    let lineas = lineas_ancla(texto);
    let es_titulo = |l: &str| l.trim().starts_with('#');
    for (i, linea) in lineas.iter().enumerate() {
        let t = linea.trim();
        let titulo = t.trim_start_matches('#').trim();
        if t.starts_with("##") && !t.starts_with("###") && titulo.eq_ignore_ascii_case("Objective")
        {
            let cuerpo: Vec<&str> = lineas[i + 1..]
                .iter()
                .take_while(|l| !es_titulo(l))
                .copied()
                .collect();
            if cuerpo.join("\n").trim().is_empty() {
                continue;
            }
            return recorta_vacios(cuerpo);
        }
    }
    let mut cita: Vec<&str> = Vec::new();
    for linea in &lineas {
        if linea.trim_start().starts_with('>') {
            cita.push(linea);
        } else if !cita.is_empty() {
            break;
        }
    }
    if !cita.is_empty() {
        return recorta_vacios(cita);
    }
    let mut parrafo: Vec<&str> = Vec::new();
    for linea in &lineas {
        let t = linea.trim();
        if parrafo.is_empty()
            && (t.is_empty()
                || es_titulo(t)
                || t.starts_with('|')
                || t.starts_with("**Level:**")
                || t.starts_with("**State:**")
                || t.starts_with("**Reviewed:**")
                || t.starts_with("**PM:**")
                || t.starts_with("**PO:**"))
        {
            continue;
        }
        if t.is_empty() || es_titulo(t) || t.starts_with('|') {
            break;
        }
        parrafo.push(linea);
    }
    recorta_vacios(parrafo)
}

/// `lineas` without its leading and trailing blank lines.
fn recorta_vacios(lineas: Vec<&str>) -> Vec<&str> {
    let inicio = lineas
        .iter()
        .position(|l| !l.trim().is_empty())
        .unwrap_or(0);
    let fin = lineas
        .iter()
        .rposition(|l| !l.trim().is_empty())
        .map_or(0, |i| i + 1);
    if inicio >= fin {
        return Vec::new();
    }
    lineas[inicio..fin].to_vec()
}
