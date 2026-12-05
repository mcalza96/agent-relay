//! `frontera.txt` debt entries: parse only (`parse_deuda`).
//!
//! The enforcement (violations, growth) stays in `gate/boundary.py` until
//! RUST-94; presign only needs the R5 topes, so only the reader ports.

use crate::Error;
use serde::{Deserialize, Serialize};

/// A debt row: `(rule, path, detail) -> ticket`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entrada {
    /// `R0`–`R7`, `T1`–`T4`.
    pub regla: String,
    /// Repo-relative path (R rules carry `ruta:detalle`).
    pub ruta: String,
    /// Numeric detail (`R5`/`R7` topes) or empty.
    pub detalle: String,
    /// The `M-NNN` ticket behind the row.
    pub ticket: String,
}

/// Parse the debt text; comments and blanks out. Fails closed on an
/// unrecognized entry and on two different numeric topes for one path,
/// exactly like `boundary.parse_deuda`.
pub fn parse_deuda(texto: Option<&str>) -> Result<Vec<Entrada>, Error> {
    let mut entradas = vec![];
    for linea in texto.unwrap_or("").lines() {
        let linea = linea.trim();
        if linea.is_empty() || linea.starts_with('#') {
            continue;
        }
        let Some((regla, ruta_detalle, ticket)) = fila(linea) else {
            return Err(Error::Deuda(format!(
                "entrada no reconocida en frontera.txt: {linea:?}"
            )));
        };
        let sep = if regla.starts_with('T') { "::" } else { ":" };
        let (ruta, detalle) = particion(ruta_detalle, sep);
        entradas.push(Entrada {
            regla: regla.to_string(),
            ruta: ruta.to_string(),
            detalle: detalle.to_string(),
            ticket: ticket.to_string(),
        });
    }
    ver_topes(&entradas)?;
    Ok(entradas)
}

/// `R5`/`R7` topes in force, path -> tope.
pub fn topes_r5(entradas: &[Entrada]) -> Vec<(String, u64)> {
    entradas
        .iter()
        .filter(|e| e.regla == "R5")
        .filter_map(|e| e.detalle.parse::<u64>().ok().map(|n| (e.ruta.clone(), n)))
        .collect()
}

/// One `REGLA RUTA # TICKET` row. No regex crate: the grammar is three
/// blank-separated tokens with `#` opening the ticket.
fn fila(linea: &str) -> Option<(&str, &str, &str)> {
    let (regla, resto) = partir_blanco(linea)?;
    if !es_regla(regla) {
        return None;
    }
    let (ruta_detalle, resto) = partir_blanco(resto)?;
    let resto = resto.trim_start();
    let ticket = resto.strip_prefix('#')?.trim();
    if ruta_detalle.is_empty() || ticket.is_empty() || ticket.contains(char::is_whitespace) {
        return None;
    }
    Some((regla, ruta_detalle, ticket))
}

/// `R0`–`R6`, `R7`, `T1`–`T4`.
fn es_regla(token: &str) -> bool {
    let bytes = token.as_bytes();
    if bytes.len() != 2 {
        return false;
    }
    match bytes[0] {
        b'R' => (b'0'..=b'7').contains(&bytes[1]),
        b'T' => (b'1'..=b'4').contains(&bytes[1]),
        _ => false,
    }
}

/// Split off the first blank-separated token.
fn partir_blanco(texto: &str) -> Option<(&str, &str)> {
    let inicio = texto.find(|c: char| !c.is_whitespace())?;
    let texto = &texto[inicio..];
    match texto.find(char::is_whitespace) {
        Some(i) => Some((&texto[..i], &texto[i..])),
        None => Some((texto, "")),
    }
}

/// Split at the first `sep` occurrence (`(before, after)`, both raw).
fn particion<'a>(texto: &'a str, sep: &str) -> (&'a str, &'a str) {
    match texto.find(sep) {
        Some(i) => (&texto[..i], &texto[i + sep.len()..]),
        None => (texto, ""),
    }
}

/// Two different numeric topes for one path fail closed in the single reader.
fn ver_topes(entradas: &[Entrada]) -> Result<(), Error> {
    let mut vistos: Vec<(&str, &str, &str)> = vec![];
    for e in entradas {
        if e.regla != "R5" && e.regla != "R7" {
            continue;
        }
        if let Some((_, _, previo)) = vistos
            .iter()
            .find(|(r, p, _)| *r == e.regla && *p == e.ruta)
        {
            if *previo != e.detalle {
                return Err(Error::Deuda(format!(
                    "dos topes para {} {}: {previo} y {} en frontera.txt",
                    e.regla, e.ruta, e.detalle
                )));
            }
            continue;
        }
        vistos.push((e.regla.as_str(), e.ruta.as_str(), e.detalle.as_str()));
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod pruebas {
    use super::*;

    #[test]
    fn parsea_r_y_t() {
        let entradas = parse_deuda(Some(
            "R1 scripts/a.py # M-1\nT2 scripts/t.py::Clase.test # M-2\n",
        ))
        .expect("parsea");
        assert_eq!(entradas.len(), 2);
        assert_eq!(entradas[0].detalle, "");
        assert_eq!(entradas[1].ruta, "scripts/t.py");
        assert_eq!(entradas[1].detalle, "Clase.test");
    }

    #[test]
    fn ignora_comentarios_y_vacias() {
        let entradas = parse_deuda(Some("# hola\n\nR5 scripts/a.py:40 # M-3\n")).expect("parsea");
        assert_eq!(entradas.len(), 1);
        assert_eq!(topes_r5(&entradas), vec![("scripts/a.py".to_string(), 40)]);
    }

    #[test]
    fn falla_cerrado_en_entrada_rara() {
        assert!(parse_deuda(Some("esto no es deuda")).is_err());
    }

    #[test]
    fn falla_cerrado_en_dos_topes() {
        assert!(parse_deuda(Some("R5 scripts/a.py:40 # M-1\nR5 scripts/a.py:50 # M-2\n")).is_err());
    }
}
