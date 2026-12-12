//! Single primitives (CONS-PRIMITIVAS): one public definition per concept
//! in its lowest owner crate. This test scans every `crates/*/src` tree and
//! fails when a table primitive (`fn <name>` at a word boundary, the same
//! shape as the acceptance `rg`) is defined outside its owner file.
//! Semantic variants live in the owner under suffixed names
//! (`ancestro_verified`, `gestion_declarada`, `flag_present`, ...) and do
//! not match the boundary, by design.

#![allow(clippy::expect_used)]

use std::path::{Path, PathBuf};

/// (primitive, owner path prefixes under `crates/`). `ahora` is owned by
/// the whole `relay-core` crate: the `Reloj` trait and its `Sistema`
/// implementation live in `entorno.rs`, and the shared test double in
/// `testkit.rs` implements that same owner trait.
/// Alias spellings of `dias_desde_civil` found as residual copies after the
/// first consolidation (reloj/mailbox/panel_live/pendientes): banned in
/// every `src` tree, owner included — the owner's name is the table one.
const BANNED_ALIASES: &[&str] = &["days_from_civil", "dias_desde_epoch"];

const TABLE: &[(&str, &[&str])] = &[
    ("ahora", &["relay-core/src/"]),
    ("dias_desde_civil", &["relay-core/src/entorno.rs"]),
    ("casa", &["relay-core/src/entorno.rs"]),
    ("es_palabra", &["relay-core/src/texto.rs"]),
    ("ancestro", &["relay-git/src/ancestro.rs"]),
    ("en_main", &["relay-git/src/ancestro.rs"]),
    ("gestion_de", &["relay-config/src/rutas.rs"]),
    ("po_de", &["relay-config/src/rutas.rs"]),
    ("repo_de", &["relay-config/src/rutas.rs"]),
    ("tomar", &["relay-cli/src/cmd/args.rs"]),
    ("flag", &["relay-cli/src/cmd/args.rs"]),
    ("relay_para_despertar", &["relay-cli/src/cmd/alarma.rs"]),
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
fn each_primitive_is_defined_only_by_its_owner() {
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
            for name in BANNED_ALIASES {
                if defines(line, name) {
                    violations.push(format!(
                        "{rel}:{}: fn {name} is a banned alias (use dias_desde_civil)",
                        i + 1
                    ));
                }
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
        "duplicate primitive definitions:\n{}",
        violations.join("\n")
    );
}
