//! Single definitions (epic net-reduce): one owner list per shared `fn`.
//! This test scans every `crates/*/src` tree and fails when a table
//! `fn <name>` at a word boundary (the same shape as the acceptance `rg`)
//! is defined outside its owner files. An empty owner list means the name
//! must not be defined in production code at all. Production means comments
//! stripped and `#[cfg(test)]` items skipped (same rule as `arch_receipts`).
//! `linea_activa` lives in `relay-request` (D9 del mapa); the engine only
//! adapts its own `Diffs` to that owner's trait.
//! Later tickets only add rows, never loosen one.

#![allow(clippy::expect_used)]

use std::path::{Path, PathBuf};

const TABLE: &[(&str, &[&str])] = &[
    ("leer_lineas", &["relay-engine/src/proyeccion/lineas.rs"]),
    ("leer_sesiones", &["relay-engine/src/proyeccion/lineas.rs"]),
    ("ruta_normal", &["relay-engine/src/proyeccion/rutas.rs"]),
    ("ruta_relativa", &["relay-engine/src/proyeccion/rutas.rs"]),
    ("repo_registrado", &["relay-engine/src/proyeccion/rutas.rs"]),
    ("linea_activa", &["relay-request/src/lineas.rs"]),
    (
        "depende_declarada",
        &["relay-engine/src/proyeccion/tickets.rs"],
    ),
    (
        "es_sin_entrega",
        &["relay-engine/src/proyeccion/tickets.rs"],
    ),
    ("temp_dirs_for", &[]),
    ("ruta_dia", &[]),
    ("fin_efectivo", &[]),
    ("ok_dueno", &[]),
];

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = std::fs::read_dir(dir).expect("read dir");
    let mut entries: Vec<_> = entries.filter_map(|e| e.ok()).collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        if path.is_dir() {
            collect_rs(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

/// Whether `line` defines `fn <name>` at a word boundary.
fn defines(line: &str, name: &str) -> bool {
    let needle = format!("fn {name}");
    let mut start = 0;
    while let Some(pos) = line[start..].find(&needle) {
        let after = start + pos + needle.len();
        let boundary = line[after..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_alphanumeric() && c != '_');
        if boundary {
            return true;
        }
        start = after;
    }
    false
}

/// Strip `//` and `/* */` comments, string-aware (double-quoted only).
/// `en_bloque` carries an open block comment across lines.
fn sin_comentarios(cruda: &str, en_bloque: &mut bool) -> String {
    let mut linea = String::new();
    let mut en_cadena = false;
    let mut escape = false;
    let bytes: Vec<char> = cruda.chars().collect();
    let mut i = 0;
    while i < bytes.len() {
        if *en_bloque {
            if bytes[i] == '*' && bytes.get(i + 1) == Some(&'/') {
                *en_bloque = false;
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
            *en_bloque = true;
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
    linea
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

/// Production lines with 1-based numbers: comments stripped, `#[cfg(test)]`
/// items skipped by brace balance (a `;`-terminated item without braces ends
/// the skip).
fn lineas_produccion(texto: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut en_bloque = false;
    let mut saltando = false;
    let mut profundidad: i32 = 0;
    let mut vio_apertura = false;
    for (idx, cruda) in texto.lines().enumerate() {
        let linea = sin_comentarios(cruda, &mut en_bloque);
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
        out.push((idx + 1, linea));
    }
    out
}

#[test]
fn each_shared_definition_lives_only_in_its_owner() {
    let root = workspace_root();
    let mut files = vec![];
    collect_rs(&root.join("crates"), &mut files);
    assert!(!files.is_empty(), "no source files scanned");

    let mut violations: Vec<String> = vec![];
    for file in &files {
        let rel = file
            .strip_prefix(root.join("crates"))
            .unwrap_or(file)
            .to_string_lossy()
            .replace('\\', "/");
        if !rel.starts_with("relay-") || !rel.contains("/src/") {
            continue;
        }
        let text = std::fs::read_to_string(file).expect("read rs file");
        for (numero, line) in lineas_produccion(&text) {
            for (name, owners) in TABLE {
                if defines(&line, name)
                    && (owners.is_empty()
                        || !owners.iter().any(|o| rel.starts_with(o)))
                {
                    let esperado = if owners.is_empty() {
                        "must not exist"
                    } else {
                        "outside its owner"
                    };
                    violations.push(format!("{rel}:{numero}: fn {name} {esperado}"));
                }
            }
        }
    }
    assert!(
        violations.is_empty(),
        "duplicate definitions:\n{}",
        violations.join("\n")
    );
}
