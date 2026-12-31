//! Touched locks: the assertions a set of commits removes from test files.
//!
//! Ports the pure half of `scripts/gate/locks.py`: scanning a unified
//! diff for removed assertion lines, and the one-line summary.
//! Git stays in the Python bridge; this module never spawns. Per-tree
//! file locks go through `fs4`, never global.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::Path;

use crate::Error;
use relay_rules::scan::es_afirmacion;

/// A removed assertion line: `(ref, path, line)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hallazgo {
    pub referencia: String,
    pub ruta: String,
    pub linea: String,
}

/// A removed function definition: the file it was in and its name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FuncionBorrada {
    pub ruta: String,
    pub nombre: String,
}

/// Current file of a `diff --git ` header (same split as Python).
fn ruta_de_encabezado(linea: &str) -> String {
    let resto = linea.trim_start_matches("diff --git ");
    let tras_a = resto.strip_prefix("a/").unwrap_or(resto);
    tras_a.split(" b/").next().unwrap_or(tras_a).to_string()
}

/// `(ref, path, line)` for every assertion line the diff removes.
///
/// `pruebas` carries the test paths (`contrato.es_test` in Python): only
/// files the suite treats as tests count.
#[must_use]
pub fn borrados_en_diff(diff: &str, referencia: &str, pruebas: &BTreeSet<String>) -> Vec<Hallazgo> {
    let mut ruta = String::new();
    let mut fuera = Vec::new();
    for linea in diff.lines() {
        if linea.starts_with("diff --git ") {
            ruta = ruta_de_encabezado(linea);
        } else if !linea.starts_with("---") {
            if let Some(contenido) = linea.strip_prefix('-') {
                if !ruta.is_empty() && pruebas.contains(&ruta) && es_afirmacion(contenido) {
                    fuera.push(Hallazgo {
                        referencia: referencia.to_string(),
                        ruta: ruta.clone(),
                        linea: contenido.trim().to_string(),
                    });
                }
            }
        }
    }
    fuera
}

fn es_caracter_ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b >= 128
}

fn saltar_espacios(bytes: &[u8], i: &mut usize) {
    while *i < bytes.len() && bytes[*i].is_ascii_whitespace() {
        *i += 1;
    }
}

/// The identifier at `i`, advancing past it.
fn leer_ident(bytes: &[u8], i: &mut usize) -> Option<(usize, usize)> {
    let inicio = *i;
    while *i < bytes.len() && es_caracter_ident(bytes[*i]) {
        *i += 1;
    }
    (inicio < *i).then_some((inicio, *i))
}

fn es_palabra_definicion(palabra: &str) -> bool {
    matches!(palabra, "fn" | "def" | "func" | "function")
}

/// The name of the definition a content line opens, if it opens one: a
/// definition keyword (`fn`, `def`, `func`, `function`) preceded only by
/// modifiers and followed by the name and its parameter list (or generic
/// parameters). A receiver in parentheses right after the keyword is
/// skipped, so a method definition names the method, not the receiver.
fn nombre_de_definicion(contenido: &str) -> Option<String> {
    let bytes = contenido.as_bytes();
    let mut i = 0;
    loop {
        saltar_espacios(bytes, &mut i);
        let b = *bytes.get(i)?;
        if es_caracter_ident(b) && !b.is_ascii_digit() {
            let (inicio, fin) = leer_ident(bytes, &mut i)?;
            if es_palabra_definicion(&contenido[inicio..fin]) {
                break;
            }
        } else if b == b'"' {
            i += 1;
            while i < bytes.len() && bytes[i] != b'"' {
                if bytes[i] == b'\\' {
                    i += 1;
                }
                i += 1;
            }
            i += 1;
        } else if matches!(b, b'(' | b')' | b',' | b':') {
            i += 1;
        } else {
            return None;
        }
    }
    saltar_espacios(bytes, &mut i);
    if bytes.get(i) == Some(&b'*') {
        i += 1;
        saltar_espacios(bytes, &mut i);
    }
    if bytes.get(i) == Some(&b'(') {
        let mut profundidad = 0usize;
        while i < bytes.len() {
            match bytes[i] {
                b'(' => profundidad += 1,
                b')' => {
                    profundidad -= 1;
                    if profundidad == 0 {
                        i += 1;
                        break;
                    }
                }
                _ => {}
            }
            i += 1;
        }
        if profundidad != 0 {
            return None;
        }
        saltar_espacios(bytes, &mut i);
    }
    let (inicio, fin) = leer_ident(bytes, &mut i)?;
    let nombre = &contenido[inicio..fin];
    if es_palabra_definicion(nombre) {
        return None;
    }
    let mut j = fin;
    saltar_espacios(bytes, &mut j);
    match bytes.get(j) {
        Some(b'(' | b'<' | b'[') => Some(nombre.to_string()),
        _ => None,
    }
}

/// Whether a content line is a test attribute: it opens with an attribute
/// or decorator marker and one of its words names a test.
fn es_atributo_de_test(contenido: &str) -> bool {
    let texto = contenido.trim();
    if !(texto.starts_with("#[") || texto.starts_with('@')) {
        return false;
    }
    let minusculas = texto.to_ascii_lowercase();
    let bytes = minusculas.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if es_caracter_ident(bytes[i]) && !bytes[i].is_ascii_digit() {
            let Some((inicio, fin)) = leer_ident(bytes, &mut i) else {
                break;
            };
            let palabra = &minusculas[inicio..fin];
            if palabra == "test" || palabra.starts_with("test_") || palabra.ends_with("_test") {
                return true;
            }
        } else {
            i += 1;
        }
    }
    false
}

struct Definicion {
    ruta: String,
    nombre: String,
    bloque: usize,
}

/// The functions `diff` deletes: definitions removed and not put back.
///
/// Counting is by name across the whole diff, so a definition moved to
/// another file does not count. A definition renamed inside one `@@`
/// block does not count either: a name the diff adds in that block and
/// removes nowhere compensates one removal of the same block. Test
/// files (`pruebas`) and definitions carrying a test attribute on the
/// line just above do not count on either side.
#[must_use]
pub fn funciones_borradas_en_diff(diff: &str, pruebas: &BTreeSet<String>) -> Vec<FuncionBorrada> {
    let mut quitadas: Vec<Definicion> = Vec::new();
    let mut agregadas: Vec<Definicion> = Vec::new();
    let mut ruta = String::new();
    let mut bloque = 0usize;
    let mut anterior: Option<String> = None;
    for linea in diff.lines() {
        if linea.starts_with("diff --git ") {
            ruta = ruta_de_encabezado(linea);
            anterior = None;
            continue;
        }
        if linea.starts_with("@@") {
            bloque += 1;
            anterior = None;
            continue;
        }
        if linea.starts_with("---") || linea.starts_with("+++") {
            continue;
        }
        let (signo, contenido) = if let Some(c) = linea.strip_prefix('-') {
            ('-', c)
        } else if let Some(c) = linea.strip_prefix('+') {
            ('+', c)
        } else if let Some(c) = linea.strip_prefix(' ') {
            (' ', c)
        } else {
            anterior = None;
            continue;
        };
        let con_test_arriba = anterior.as_deref().is_some_and(es_atributo_de_test);
        anterior = Some(contenido.to_string());
        if signo == ' ' || ruta.is_empty() || pruebas.contains(&ruta) || con_test_arriba {
            continue;
        }
        let Some(nombre) = nombre_de_definicion(contenido) else {
            continue;
        };
        let definicion = Definicion {
            ruta: ruta.clone(),
            nombre,
            bloque,
        };
        if signo == '-' {
            quitadas.push(definicion);
        } else {
            agregadas.push(definicion);
        }
    }
    let nombres_quitados: BTreeSet<&str> = quitadas.iter().map(|d| d.nombre.as_str()).collect();
    let mut emparejada = vec![false; quitadas.len()];
    // Same names first: a definition put back anywhere is never the one a
    // rename of its block accounts for.
    for agregada in &agregadas {
        let misma_ruta = quitadas.iter().enumerate().find(|(qi, q)| {
            !emparejada[*qi] && q.nombre == agregada.nombre && q.ruta == agregada.ruta
        });
        let cualquiera = quitadas
            .iter()
            .enumerate()
            .find(|(qi, q)| !emparejada[*qi] && q.nombre == agregada.nombre);
        if let Some((qi, _)) = misma_ruta.or(cualquiera) {
            emparejada[qi] = true;
        }
    }
    for agregada in &agregadas {
        if nombres_quitados.contains(agregada.nombre.as_str()) {
            continue;
        }
        let compensada = quitadas
            .iter()
            .enumerate()
            .find(|(qi, q)| !emparejada[*qi] && q.bloque == agregada.bloque);
        if let Some((qi, _)) = compensada {
            emparejada[qi] = true;
        }
    }
    quitadas
        .into_iter()
        .zip(emparejada)
        .filter_map(|(d, pareada)| {
            (!pareada).then_some(FuncionBorrada {
                ruta: d.ruta,
                nombre: d.nombre,
            })
        })
        .collect()
}

/// Files named by [`resumen`] in a caller-facing message: fixed short
/// for every caller, so no aviso pastes a long file list. The assertion
/// count in the text is always exact; only the file list is capped.
pub const ARCHIVOS_EN_RESUMEN: usize = 3;

/// One line for a message: how many, and in which files.
#[must_use]
pub fn resumen(hallados: &[Hallazgo], archivos: usize) -> String {
    let mut rutas: Vec<&str> = hallados.iter().map(|h| h.ruta.as_str()).collect();
    rutas.sort();
    rutas.dedup();
    let mas = if rutas.len() > archivos {
        format!(" y {} más", rutas.len() - archivos)
    } else {
        String::new()
    };
    let muestra = rutas
        .into_iter()
        .take(archivos)
        .collect::<Vec<_>>()
        .join(", ");
    format!("{} assert borrados en {muestra}{mas}", hallados.len())
}

/// Release a lock taken with [`tomar`].
pub fn soltar(archivo: &std::fs::File, ruta: &Path) -> Result<(), Error> {
    fs4::FileExt::unlock(archivo).map_err(|e| Error::Io {
        path: ruta.display().to_string(),
        reason: e.to_string(),
    })
}
