//! Single definitions behind `armar` (NR-ENGINE-PROYECCION): one owner file
//! per shared reader or predicate of the projection. This test scans every
//! `crates/*/src` tree and fails when a table `fn <name>` at a word boundary
//! (the same shape as the acceptance `rg`) is defined outside its owner file.
//! `linea_activa` lives in `relay-request` (D9 del mapa); the engine only
//! adapts its own `Diffs` to that owner's trait.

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

#[test]
fn each_projection_reader_is_defined_only_by_its_owner() {
    let root = workspace_root();
    let mut files = vec![];
    collect_rs(&root.join("crates"), &mut files);
    assert!(!files.is_empty(), "no source files scanned");

    let mut violations: Vec<String> = vec![];
    let mut owner_hits: Vec<&str> = vec![];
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
        for (i, line) in text.lines().enumerate() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            for (name, owners) in TABLE {
                if defines(line, name) {
                    if owners.iter().any(|o| rel.starts_with(o)) {
                        if !owner_hits.contains(name) {
                            owner_hits.push(name);
                        }
                    } else {
                        violations.push(format!("{rel}:{}: fn {name} outside its owner", i + 1));
                    }
                }
            }
        }
    }
    for (name, _) in TABLE {
        assert!(
            owner_hits.contains(name),
            "owner of {name} defines no `fn {name}` (stale table?)"
        );
    }
    assert!(
        violations.is_empty(),
        "duplicate projection definitions:\n{}",
        violations.join("\n")
    );
}

/// Single time primitives (NR-ENGINE-DESPERTAR): one definition each in
/// `relay-core/src/tiempo.rs`, the same shape as the acceptance `rg` over
/// `crates/relay-engine/src crates/relay-cli/src crates/relay-core/src`.
/// Only the three measured trees are scanned: same-name helpers in other
/// crates (`relay-log`'s `instante_de`, `relay-observe`'s civil dates) are
/// different functions in another domain and stay out of this table.
const TIEMPO: &[&str] = &[
    "parsear_iso",
    "iso_segundos",
    "parsear_estampa",
    "waketime_de",
    "instante_de",
    "civil_desde_dias",
    "ahora_iso",
];

#[test]
fn each_tiempo_primitive_is_defined_only_in_tiempo() {
    let root = workspace_root();
    let mut files = vec![];
    for arbol in ["relay-engine/src", "relay-cli/src", "relay-core/src"] {
        collect_rs(&root.join("crates").join(arbol), &mut files);
    }
    assert!(!files.is_empty(), "no source files scanned");

    let mut violations: Vec<String> = vec![];
    let mut owner_hits: Vec<&str> = vec![];
    for file in &files {
        let rel = file
            .strip_prefix(root.join("crates"))
            .unwrap_or(file)
            .to_string_lossy()
            .replace('\\', "/");
        let Ok(text) = std::fs::read_to_string(file) else {
            continue;
        };
        for (i, line) in text.lines().enumerate() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            for name in TIEMPO {
                if defines(line, name) {
                    if rel == "relay-core/src/tiempo.rs" {
                        if !owner_hits.contains(name) {
                            owner_hits.push(name);
                        }
                    } else {
                        violations.push(format!("{rel}:{}: fn {name} outside its owner", i + 1));
                    }
                }
            }
        }
    }
    for name in TIEMPO {
        assert!(
            owner_hits.contains(name),
            "owner of {name} defines no `fn {name}` (stale table?)"
        );
    }
    assert!(
        violations.is_empty(),
        "duplicate time definitions:\n{}",
        violations.join("\n")
    );
}
