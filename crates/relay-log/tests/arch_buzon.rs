//! Architecture ratchet (FUENTE-UNICA-S3, plan step 5): no mailbox-view file
//! IO may (re)appear outside the two doors in `relay-notify`.
//!
//! Scanned: every `crates/*/src/**/*.rs`, production code only (comments
//! stripped, `#[cfg(test)]` items skipped — test fixtures may stage legacy
//! files freely). A file hits when its production code builds a mailbox-view
//! path: since the cut, message rows are `mensaje.*` facts in `eventos.db`
//! and the `.md` files are generated views. The hit set must equal the
//! allowlist EXACTLY:
//!
//! - `relay-notify/src/semilla.rs` — the one-time legacy importer (the only
//!   production code that parses a pre-cut `<buzon>.md`, its `.md.seq`
//!   sidecar and its `archivo/` rows).
//! - `relay-notify/src/mailbox.rs` — the single writer: it owns the live
//!   view path (`<buzon>.md`) and appends the monthly archive views. Rows
//!   still come from the events; the files are never read for rows.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Mailbox-view path shapes: the dead `.md.seq` sidecar, the legacy live
/// path, the live view path and the monthly archive view path.
const PATTERNS: [&str; 4] = [".md.seq", "{buzon}.md", "\"{}.md\"", "-{mes}.md"];

const ALLOWLIST: &[&str] = &[
    "crates/relay-notify/src/mailbox.rs",
    "crates/relay-notify/src/semilla.rs",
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

fn is_hit(path: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else {
        return false;
    };
    production_lines(&text)
        .iter()
        .any(|l| PATTERNS.iter().any(|p| l.contains(p)))
}

fn collect(dir: &Path, root: &Path, out: &mut BTreeSet<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, root, out);
        } else if path.extension().is_some_and(|x| x == "rs") && is_hit(&path) {
            out.insert(
                path.strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/"),
            );
        }
    }
}

#[test]
fn no_mailbox_view_file_io_outside_the_doors() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root above crates/relay-log")
        .to_path_buf();
    let mut found = BTreeSet::new();
    let crates_dir = root.join("crates");
    let Ok(crates) = std::fs::read_dir(&crates_dir) else {
        panic!("no crates dir at {}", crates_dir.display());
    };
    for crate_dir in crates.flatten() {
        let src = crate_dir.path().join("src");
        if !src.is_dir() {
            continue;
        }
        collect(&src, &root, &mut found);
    }
    let allowed: BTreeSet<String> = ALLOWLIST.iter().map(|s| (*s).to_string()).collect();
    if found == allowed {
        return;
    }
    let extra: Vec<&String> = found.difference(&allowed).collect();
    let drained: Vec<&String> = allowed.difference(&found).collect();
    panic!(
        "mailbox-view file hits changed (ratchet):\n\
         new hits (route mailbox rows through relay-notify Mailbox / relay_log::buzon): {extra:?}\n\
         drained allowlist entries (remove them above): {drained:?}"
    );
}
