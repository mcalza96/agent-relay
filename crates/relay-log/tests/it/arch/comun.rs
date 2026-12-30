//! Shared scanner of the architecture ratchets: production lines of every
//! `crates/*/src` file (comments stripped, `#[cfg(test)]` items skipped).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The workspace root above `crates/relay-log`.
pub fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root above crates/relay-log")
        .to_path_buf()
}

/// Strips `//` and `/* */` comments, string-aware (double-quoted only).
pub fn strip_comments(text: &str) -> Vec<String> {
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

pub fn brace_delta(line: &str) -> i32 {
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
pub fn production_lines(text: &str) -> Vec<String> {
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

/// For each of `patterns`, the files under `src` whose production code names
/// it. One walk serves them all: every file is read and stripped once.
pub fn hits(root: &Path, patterns: &[&str]) -> Vec<BTreeSet<String>> {
    let mut found = vec![BTreeSet::new(); patterns.len()];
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
            {
                let text = std::fs::read_to_string(&path).unwrap_or_default();
                let lines = production_lines(&text);
                let name = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                for (files, pattern) in found.iter_mut().zip(patterns) {
                    if lines.iter().any(|l| l.contains(pattern)) {
                        files.insert(name.clone());
                    }
                }
            }
        }
    }
    found
}

fn is_hit(path: &Path, patterns: &[&str]) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else {
        return false;
    };
    production_lines(&text)
        .iter()
        .any(|l| patterns.iter().any(|p| l.contains(p)))
}

fn collect(dir: &Path, root: &Path, patterns: &[&str], out: &mut BTreeSet<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, root, patterns, out);
        } else if path.extension().is_some_and(|x| x == "rs") && is_hit(&path, patterns) {
            out.insert(
                path.strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/"),
            );
        }
    }
}

/// The `crates/*/src` files whose production code names any of `patterns`
/// (`relay-log` itself skipped when `skip_relay_log`) must equal `allowlist`
/// exactly; `what` and `hint` name the ratchet in the failure.
pub fn ratchet(
    patterns: &[&str],
    skip_relay_log: bool,
    allowlist: &[&str],
    what: &str,
    hint: &str,
) {
    let root = workspace_root();
    let mut found = BTreeSet::new();
    let crates_dir = root.join("crates");
    let Ok(crates) = std::fs::read_dir(&crates_dir) else {
        panic!("no crates dir at {}", crates_dir.display());
    };
    for crate_dir in crates.flatten() {
        let src = crate_dir.path().join("src");
        if (skip_relay_log && crate_dir.file_name() == "relay-log") || !src.is_dir() {
            continue;
        }
        collect(&src, &root, patterns, &mut found);
    }
    let allowed: BTreeSet<String> = allowlist.iter().map(|s| (*s).to_string()).collect();
    if found == allowed {
        return;
    }
    let extra: Vec<&String> = found.difference(&allowed).collect();
    let drained: Vec<&String> = allowed.difference(&found).collect();
    panic!(
        "{what} changed (ratchet):\n\
         new hits ({hint}): {extra:?}\n\
         drained allowlist entries (remove them above): {drained:?}"
    );
}

/// Each retired literal may be named in production code only by its listed files.
pub fn literals(patterns: &[(&str, &[&str])]) {
    let root = workspace_root();
    let names: Vec<&str> = patterns.iter().map(|(pattern, _)| *pattern).collect();
    for ((pattern, allowed), found) in patterns.iter().zip(hits(&root, &names)) {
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
