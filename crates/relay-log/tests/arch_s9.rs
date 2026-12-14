//! Architecture ratchet (FUENTE-UNICA-S9): the residual rewritten state
//! files under `.sesiones/` (the away window, the macOS sleep cache and
//! the token-sample baseline) live in the `estado_residual` table of
//! `eventos.db` through `relay_log::estado`; no production writer touches
//! those files any more.
//!
//! Scanned: every `crates/*/src/**/*.rs`, production code only (`//` and
//! `/* */` comments stripped, `#[cfg(test)]` items skipped — tests stage
//! legacy files freely). Literals and their exact allowlists:
//!
//! - `".sesiones` (a quoted path opening): the directory itself may still be named only by the
//!   lock/queue/evidence infrastructure (the gate queue and its lock, the
//!   daemon motor state, the merge lock, gate run logs and the raw
//!   per-test durations, the append-only telemetry ledgers), by the
//!   frozen legacy readers (`relay-log` import/consultas and the away /
//!   token-sample fallbacks), by the archivers/watchers of the raw
//!   logs and by the read-only metrics reader of the token-sample ledger
//!   (`relay-observe` metricas fuentes: METRICAS-POR-PR reads
//!   `.sesiones/tokens.jsonl` without writing it). Any new production
//!   writer of the directory fails here.
//! - `"away.json"`: only `relay-cli/away.rs` (the frozen fallback path).
//! - `"tokens-muestras.json"`: only `relay-cli/despertar_tokens.rs`
//!   (the frozen fallback path).
//! - `"reposo.json"` and `"main-rojo-avisado"`: nobody — the sleep cache
//!   is a row now and the main-red sentinel is dead.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// (literal, files allowed to name it in production code).
const PATTERNS: &[(&str, &[&str])] = &[
    (
        "\".sesiones",
        &[
            "crates/relay-board/src/archivar.rs",
            "crates/relay-cli/src/cmd/archivar_cola.rs",
            "crates/relay-cli/src/cmd/away.rs",
            "crates/relay-cli/src/cmd/costo_fondo.rs",
            "crates/relay-cli/src/cmd/despertar_tokens.rs",
            "crates/relay-cli/src/cmd/panel_live.rs",
            "crates/relay-cli/src/cmd/verificar.rs",
            "crates/relay-config/src/rutas.rs",
            "crates/relay-engine/src/daemon.rs",
            "crates/relay-engine/src/merge_cadena.rs",
            "crates/relay-engine/src/merge_encolar.rs",
            "crates/relay-engine/src/motor_real.rs",
            "crates/relay-engine/src/recursos.rs",
            "crates/relay-gate/src/cola_io.rs",
            "crates/relay-gate/src/delivery.rs",
            "crates/relay-log/src/consultas.rs",
            "crates/relay-log/src/importar.rs",
            "crates/relay-log/src/notice.rs",
            "crates/relay-notify/src/sin_registro.rs",
            "crates/relay-observe/src/metricas/fuentes.rs",
            "crates/relay-observe/src/observar/mod.rs",
        ],
    ),
    ("\"away.json\"", &["crates/relay-cli/src/cmd/away.rs"]),
    (
        "\"tokens-muestras.json\"",
        &["crates/relay-cli/src/cmd/despertar_tokens.rs"],
    ),
    ("\"reposo.json\"", &[]),
    ("\"main-rojo-avisado\"", &[]),
];

/// Strips `//` and `/* */` comments, string-aware (double-quoted only).
fn strip_comments(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_block = false;
    for raw in text.lines() {
        let mut line = String::new();
        let mut in_string = false;
        let mut escape = false;
        let bytes: Vec<char> = raw.chars().collect();
        let mut i = 0;
        while i < bytes.len() {
            if in_block {
                if bytes[i] == '*' && bytes.get(i + 1) == Some(&'/') {
                    in_block = false;
                    i += 2;
                } else {
                    i += 1;
                }
                continue;
            }
            if in_string {
                line.push(bytes[i]);
                if escape {
                    escape = false;
                } else if bytes[i] == '\\' {
                    escape = true;
                } else if bytes[i] == '"' {
                    in_string = false;
                }
                i += 1;
                continue;
            }
            if bytes[i] == '/' && bytes.get(i + 1) == Some(&'*') {
                in_block = true;
                i += 2;
                continue;
            }
            if bytes[i] == '/' && bytes.get(i + 1) == Some(&'/') {
                break;
            }
            line.push(bytes[i]);
            if bytes[i] == '"' {
                in_string = true;
            }
            i += 1;
        }
        out.push(line);
    }
    out
}

fn brace_delta(line: &str) -> i32 {
    let mut delta = 0;
    let mut in_string = false;
    let mut escape = false;
    for c in line.chars() {
        if in_string {
            if escape {
                escape = false;
            } else if c == '\\' {
                escape = true;
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        match c {
            '"' => in_string = true,
            '{' => delta += 1,
            '}' => delta -= 1,
            _ => {}
        }
    }
    delta
}

/// Production lines: comment-stripped, `#[cfg(test)]` items skipped by
/// brace balance (a `;`-terminated item without braces ends the skip).
fn production_lines(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut skipping = false;
    let mut depth = 0;
    let mut saw_open = false;
    for line in strip_comments(text) {
        if skipping {
            let d = brace_delta(&line);
            if d > 0 {
                saw_open = true;
            }
            depth += d;
            if saw_open && depth <= 0 {
                skipping = false;
                depth = 0;
                saw_open = false;
            } else if !saw_open && line.trim().ends_with(';') {
                skipping = false;
            }
            continue;
        }
        if line.contains("#[cfg(test)]") {
            skipping = true;
            depth = 0;
            saw_open = false;
            let d = brace_delta(&line);
            depth += d;
            if d > 0 {
                saw_open = true;
            }
            continue;
        }
        out.push(line);
    }
    out
}

/// Files under `src` whose production code names `pattern`.
fn hits(root: &Path, pattern: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut stack = vec![root.join("crates")];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|x| x == "rs")
                && path.components().any(|c| c.as_os_str() == "src")
                && production_lines(&std::fs::read_to_string(&path).unwrap_or_default())
                    .iter()
                    .any(|l| l.contains(pattern))
            {
                found.insert(
                    path.strip_prefix(root)
                        .unwrap_or(&path)
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
            }
        }
    }
    found
}

#[test]
fn no_production_writer_touches_the_retired_residual_state_files() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root above crates/relay-log")
        .to_path_buf();
    for (pattern, allowed) in PATTERNS {
        let found = hits(&root, pattern);
        let want: BTreeSet<String> = allowed.iter().map(|s| (*s).to_string()).collect();
        if found == want {
            continue;
        }
        let extra: Vec<&String> = found.difference(&want).collect();
        let missing: Vec<&String> = want.difference(&found).collect();
        panic!(
            "retired literal {pattern:?}: unexpected hits {extra:?}, \
             missing allowlist hits {missing:?}"
        );
    }
}
