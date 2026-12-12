//! Architecture ratchet (FUENTE-UNICA-S5, plan step 5): no gate-book file
//! IO may (re)appear outside `relay-log`.
//!
//! Scanned: every `crates/*/src/**/*.rs` outside `crates/relay-log`,
//! production code only (comments stripped, `#[cfg(test)]` items skipped —
//! test fixtures may stage legacy files freely). A file hits when its
//! production code mentions `gates.jsonl` or `gates-archivo.jsonl`: since
//! the cut, gate results are `gate.finished` events in `eventos.db` and the
//! only doors are `relay_log::gate` (write) and `relay_log::consultas::
//! gate_rows*` (read). The hit set must equal the allowlist EXACTLY.
//!
//! Allowlist (one entry, data not IO): `relay-dist/src/presets.rs` — the
//! HUMO smoke-evidence strings cite real historical runs (path + sha +
//! test counts) as evidence text; nothing opens them.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

const PATTERNS: [&str; 2] = ["gates.jsonl", "gates-archivo.jsonl"];

const ALLOWLIST: &[&str] = &["crates/relay-dist/src/presets.rs"];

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

fn es_hit(ruta: &Path) -> bool {
    let Ok(texto) = std::fs::read_to_string(ruta) else {
        return false;
    };
    lineas_produccion(&texto)
        .iter()
        .any(|l| PATTERNS.iter().any(|p| l.contains(p)))
}

fn recolectar(dir: &Path, raiz: &Path, out: &mut BTreeSet<String>) {
    let Ok(entradas) = std::fs::read_dir(dir) else {
        return;
    };
    for entrada in entradas.flatten() {
        let ruta = entrada.path();
        if ruta.is_dir() {
            recolectar(&ruta, raiz, out);
        } else if ruta.extension().is_some_and(|x| x == "rs") && es_hit(&ruta) {
            out.insert(
                ruta.strip_prefix(raiz)
                    .unwrap_or(&ruta)
                    .to_string_lossy()
                    .replace('\\', "/"),
            );
        }
    }
}

#[test]
fn no_gate_book_file_io_outside_relay_log() {
    let raiz = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root above crates/relay-log")
        .to_path_buf();
    let mut encontrados = BTreeSet::new();
    let crates_dir = raiz.join("crates");
    let Ok(crates) = std::fs::read_dir(&crates_dir) else {
        panic!("no crates dir at {}", crates_dir.display());
    };
    for crate_dir in crates.flatten() {
        let src = crate_dir.path().join("src");
        if crate_dir.file_name() == "relay-log" || !src.is_dir() {
            continue;
        }
        recolectar(&src, &raiz, &mut encontrados);
    }
    let permitidos: BTreeSet<String> = ALLOWLIST.iter().map(|s| (*s).to_string()).collect();
    if encontrados == permitidos {
        return;
    }
    let nuevos: Vec<&String> = encontrados.difference(&permitidos).collect();
    let drenados: Vec<&String> = permitidos.difference(&encontrados).collect();
    panic!(
        "gate-book file hits outside relay-log changed (ratchet):\n\
         new hits (route gate results through relay_log::gate / gate_rows): {nuevos:?}\n\
         drained allowlist entries (remove them above): {drenados:?}"
    );
}
