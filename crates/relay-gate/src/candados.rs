//! Touched locks: the assertions a set of commits removes from test files.
//!
//! Ports the pure half of `scripts/gate/locks.py`: scanning a unified
//! diff for removed assertion or skip lines, and the one-line summary.
//! Git stays in the Python bridge; this module never spawns. Per-tree
//! file locks go through `fs4`, never global.

use fs4::FileExt;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs::OpenOptions;
use std::path::Path;

use crate::Error;

/// A removed assertion line: `(ref, path, line)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hallazgo {
    pub referencia: String,
    pub ruta: String,
    pub linea: String,
}

fn es_borde(palabra: u8) -> bool {
    !(palabra.is_ascii_alphanumeric() || palabra == b'_')
}

/// Index by bytes: `i` walks every byte, so slicing the `str` at `i` panics
/// inside a multi-byte char (`·`, M-6490). `j` stops at a lead byte, a boundary.
/// `ASSERTION = \b(assert\w*|expect)\s*[.(]|\.should\b|\bassert\s`.
fn es_afirmacion(linea: &str) -> bool {
    let bytes = linea.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'.'
            && bytes[i + 1..].starts_with(b"should")
            && (i == 0 || es_borde(bytes[i - 1]))
        {
            let fin = i + 1 + "should".len();
            if fin >= bytes.len() || es_borde(bytes[fin]) {
                return true;
            }
        }
        let largo = if bytes[i..].starts_with(b"assert") || bytes[i..].starts_with(b"expect") {
            6
        } else {
            0
        };
        if largo > 0 && (i == 0 || es_borde(bytes[i - 1])) {
            let mut j = i + largo;
            while j < bytes.len() && !es_borde(bytes[j]) {
                j += 1;
            }
            let resto = linea[j..].trim_start();
            if resto.starts_with('(') || resto.starts_with('.') {
                return true;
            }
            // Bare `assert <expr>`: the space is the separator, so it must be
            // read before trimming (`\bassert\s` in Python).
            if largo == 6
                && j == i + 6
                && bytes[i..i + 6] == *b"assert"
                && linea[j..].chars().next().is_some_and(|c| c.is_whitespace())
            {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// `SKIP = @unittest\.skip\w*\b|self\.skipTest\s*\(|pytest\.mark\.skip\w*\b`.
fn es_omision(linea: &str) -> bool {
    /// `prefijo` + `\w*` + borde (o fin).
    fn con_sufijo_y_borde(texto: &str, prefijo: &str) -> bool {
        let Some(resto) = texto.strip_prefix(prefijo) else {
            return false;
        };
        let pos = resto
            .bytes()
            .position(|b| !(b.is_ascii_alphanumeric() || b == b'_'))
            .unwrap_or(resto.len());
        pos == resto.len() || es_borde(resto.as_bytes()[pos])
    }

    let texto = linea.trim_start();
    if con_sufijo_y_borde(texto, "@unittest.skip") || con_sufijo_y_borde(texto, "pytest.mark.skip")
    {
        return true;
    }
    if let Some(resto) = texto.strip_prefix("self.skipTest") {
        return resto.trim_start().starts_with('(');
    }
    false
}

/// `NUEVO_TEST` (without the leading `+`): a hunk creating its own test.
fn es_test_nuevo(linea: &str) -> bool {
    let texto = linea.trim_start();
    if texto.starts_with("def test_") {
        return true;
    }
    if let Some(resto) = texto.strip_prefix("class") {
        if resto.starts_with(|c: char| c.is_whitespace()) {
            let nombre: String = resto
                .trim_start()
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            if !nombre.is_empty() && nombre.ends_with("Test") {
                return true;
            }
        }
    }
    if let Some(resto) = texto.strip_prefix("test") {
        if resto.trim_start().starts_with('(') {
            return true;
        }
    }
    false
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

/// `(ref, path, line)` for every skip added to a test that already existed.
///
/// A skip inside a hunk that creates its own test does not count.
#[must_use]
pub fn omisiones_en_diff(
    diff: &str,
    referencia: &str,
    pruebas: &BTreeSet<String>,
) -> Vec<Hallazgo> {
    fn volcar(
        hunk: &mut Vec<String>,
        ruta: &str,
        referencia: &str,
        pruebas: &BTreeSet<String>,
        fuera: &mut Vec<Hallazgo>,
    ) {
        if hunk.is_empty() || ruta.is_empty() || !pruebas.contains(ruta) {
            hunk.clear();
            return;
        }
        if !hunk.iter().any(|l| es_test_nuevo(&l[1..])) {
            for linea in hunk.iter() {
                let texto = linea[1..].trim();
                if es_omision(texto) {
                    fuera.push(Hallazgo {
                        referencia: referencia.to_string(),
                        ruta: ruta.to_string(),
                        linea: texto.to_string(),
                    });
                }
            }
        }
        hunk.clear();
    }

    let mut ruta = String::new();
    let mut hunk: Vec<String> = Vec::new();
    let mut fuera = Vec::new();
    for linea in diff.lines() {
        if linea.starts_with("diff --git ") {
            volcar(&mut hunk, &ruta, referencia, pruebas, &mut fuera);
            ruta = ruta_de_encabezado(linea);
        } else if linea.starts_with("@@") {
            volcar(&mut hunk, &ruta, referencia, pruebas, &mut fuera);
        } else if linea.starts_with('+') && !linea.starts_with("+++") {
            hunk.push(linea.to_string());
        }
    }
    volcar(&mut hunk, &ruta, referencia, pruebas, &mut fuera);
    fuera
}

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

/// Take a per-tree exclusive lock; blocks like the old `fcntl` one.
pub fn take_lock(ruta: &Path) -> Result<std::fs::File, Error> {
    let archivo = OpenOptions::new()
        .create(true)
        .append(true)
        .open(ruta)
        .map_err(|e| Error::Io {
            path: ruta.display().to_string(),
            reason: e.to_string(),
        })?;
    archivo.lock().map_err(|e| Error::Io {
        path: ruta.display().to_string(),
        reason: e.to_string(),
    })?;
    Ok(archivo)
}

/// Release a lock taken with [`tomar`].
pub fn soltar(archivo: &std::fs::File, ruta: &Path) -> Result<(), Error> {
    FileExt::unlock(archivo).map_err(|e| Error::Io {
        path: ruta.display().to_string(),
        reason: e.to_string(),
    })
}
