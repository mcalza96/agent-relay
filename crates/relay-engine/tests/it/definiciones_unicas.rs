//! Architecture ratchet (NR-ENGINE-MUERTOS): one definition table for the
//! engine. Each row names a `fn`/trait and the single file that may define
//! it; an empty owner means the name must not be defined anywhere under
//! `crates/relay-engine/src` (production code: line/block comments stripped,
//! `#[cfg(test)]` items skipped, same rule as `arch_receipts`).
//!
//! The rows below are the names this ticket deletes, so their owner is
//! empty. Later tickets only add rows, never loosen one: a reappearing
//! definition fails, and so does a row whose symbol is gone from `src`
//! but still listed (remove the row instead). The table only shrinks
//! toward zero hits.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// `(symbol, owner file)`: empty owner = no definition allowed in `src/`.
const DUENOS: &[(&str, &str)] = &[
    ("temp_dirs_for", ""),
    ("ruta_dia", ""),
    ("fin_efectivo", ""),
    ("ok_dueno", ""),
];

/// Strips `//` and `/* */` comments, string-aware (double-quoted only).
fn sin_comentarios(texto: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut en_bloque = false;
    for cruda in texto.lines() {
        let mut linea = String::new();
        let mut en_cadena = false;
        let mut escape = false;
        let bytes: Vec<char> = cruda.chars().collect();
        let mut i = 0;
        while i < bytes.len() {
            if en_bloque {
                if bytes[i] == '*' && bytes.get(i + 1) == Some(&'/') {
                    en_bloque = false;
                    i += 2;
                } else {
                    i += 1;
                }
                continue;
            }
            if en_cadena {
                linea.push(bytes[i]);
                if escape {
                    escape = false;
                } else if bytes[i] == '\\' {
                    escape = true;
                } else if bytes[i] == '"' {
                    en_cadena = false;
                }
                i += 1;
                continue;
            }
            if bytes[i] == '/' && bytes.get(i + 1) == Some(&'*') {
                en_bloque = true;
                i += 2;
                continue;
            }
            if bytes[i] == '/' && bytes.get(i + 1) == Some(&'/') {
                break;
            }
            linea.push(bytes[i]);
            if bytes[i] == '"' {
                en_cadena = true;
            }
            i += 1;
        }
        out.push(linea);
    }
    out
}

fn delta_llaves(linea: &str) -> i32 {
    let mut delta = 0;
    let mut en_cadena = false;
    let mut escape = false;
    for c in linea.chars() {
        if en_cadena {
            if escape {
                escape = false;
            } else if c == '\\' {
                escape = true;
            } else if c == '"' {
                en_cadena = false;
            }
            continue;
        }
        match c {
            '"' => en_cadena = true,
            '{' => delta += 1,
            '}' => delta -= 1,
            _ => {}
        }
    }
    delta
}

/// Production lines: comment-stripped, `#[cfg(test)]` items skipped by
/// brace balance (a `;`-terminated item without braces ends the skip).
fn lineas_produccion(texto: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut saltando = false;
    let mut profundidad = 0;
    let mut vio_apertura = false;
    for linea in sin_comentarios(texto) {
        if saltando {
            let d = delta_llaves(&linea);
            if d > 0 {
                vio_apertura = true;
            }
            profundidad += d;
            if vio_apertura && profundidad <= 0 {
                saltando = false;
                profundidad = 0;
                vio_apertura = false;
            } else if !vio_apertura && linea.trim().ends_with(';') {
                saltando = false;
            }
            continue;
        }
        if linea.contains("#[cfg(test)]") {
            saltando = true;
            profundidad = 0;
            vio_apertura = false;
            let d = delta_llaves(&linea);
            profundidad += d;
            if d > 0 {
                vio_apertura = true;
            }
            continue;
        }
        out.push(linea);
    }
    out
}

fn define_en(texto: &str, simbolo: &str) -> bool {
    lineas_produccion(texto).iter().any(|l| {
        l.split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .collect::<Vec<_>>()
            .windows(2)
            .any(|w| w == ["fn", simbolo])
    })
}

fn recolectar(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entradas) = std::fs::read_dir(dir) else {
        return;
    };
    for entrada in entradas.flatten() {
        let ruta = entrada.path();
        if ruta.is_dir() {
            recolectar(&ruta, out);
        } else if ruta.extension().is_some_and(|x| x == "rs") {
            out.push(ruta);
        }
    }
}

#[test]
fn los_muertos_no_reaparecen() {
    let raiz = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root above crates/relay-engine")
        .to_path_buf();
    let src = raiz.join("crates/relay-engine/src");
    let mut archivos = Vec::new();
    recolectar(&src, &mut archivos);
    let mut rotos = Vec::new();
    for (simbolo, dueno) in DUENOS {
        let mut definidos = BTreeSet::new();
        for ruta in &archivos {
            let Ok(texto) = std::fs::read_to_string(ruta) else {
                continue;
            };
            if define_en(&texto, simbolo) {
                definidos.insert(
                    ruta.strip_prefix(&raiz)
                        .unwrap_or(ruta)
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
            }
        }
        let esperado: BTreeSet<String> = if dueno.is_empty() {
            BTreeSet::new()
        } else {
            BTreeSet::from([(*dueno).to_string()])
        };
        if definidos != esperado {
            rotos.push(format!(
                "{simbolo}: definido en {definidos:?}, esperado {esperado:?}"
            ));
        }
    }
    assert!(
        rotos.is_empty(),
        "definiciones unicas rotas (solo achicable: borra la definicion o fija su dueno):\n{}",
        rotos.join("\n")
    );
}
