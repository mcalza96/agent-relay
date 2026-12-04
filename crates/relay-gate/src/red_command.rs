//! Build of the bounded red argv (outside the core).
//!
//! Ports `scripts/gate/comando_rojo.py` without importing the contract or the
//! gate: template, gate command and discovery come from the caller.

use std::collections::BTreeMap;
use std::path::Path;

/// `shlex.quote`: quotes only when the text needs it.
#[must_use]
pub fn quote(text: &str) -> String {
    let safe = !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"@%+=:,./-_".contains(&b));
    if safe {
        text.to_string()
    } else {
        format!("'{}'", text.replace('\'', "'\\''"))
    }
}

/// Decision outcome: command, extra env and tests run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Build {
    pub command: Option<String>,
    pub extra_env: BTreeMap<String, String>,
    pub tests: Vec<String>,
}

/// Rewrite of the discovery command: drop `discover -s DIR`, filter
/// `__init__` and non-identifier names, return `(argv, DIR)`.
fn incremental(gate_command: &str, stems: &[String]) -> Option<(String, String)> {
    let parts: Vec<&str> = gate_command.split_whitespace().collect();
    let dir_index = parts.iter().position(|p| *p == "-s")?;
    let discovery_dir = *parts.get(dir_index + 1)?;
    let mut argv: Vec<String> = Vec::new();
    let mut i = 0;
    while i < parts.len() {
        if parts[i] == "discover" || parts[i] == "-s" {
            if parts[i] == "-s" {
                i += 1; // directory already taken
            }
        } else {
            argv.push(parts[i].to_string());
        }
        i += 1;
    }
    let valid: Vec<String> = stems
        .iter()
        .filter(|name| {
            name.as_str() != "__init__"
                && !name.is_empty()
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        })
        .cloned()
        .collect();
    let without_init: Vec<&String> = stems.iter().filter(|s| s.as_str() != "__init__").collect();
    if valid.len() != without_init.len() {
        return None; // an invalid name does not relax validation
    }
    argv.extend(valid);
    Some((argv.join(" "), discovery_dir.to_string()))
}

/// Build the bounded red from contract-filtered paths.
#[must_use]
pub fn build(
    paths: &[String],
    template: Option<&str>,
    gate_command: &str,
    discovery: Option<&str>,
) -> Build {
    let paths: Vec<String> = {
        let mut sorted = paths.to_vec();
        sorted.sort();
        sorted.dedup();
        sorted
    };
    if let Some(template) = template {
        let listed = paths.iter().map(|r| quote(r)).collect::<Vec<_>>().join(" ");
        return Build {
            command: Some(template.replace("{tests}", &listed)),
            extra_env: BTreeMap::new(),
            tests: paths,
        };
    }
    let pys: Vec<&String> = paths.iter().filter(|r| r.ends_with(".py")).collect();
    if let Some(directory) = discovery {
        let prefix = if directory == "." || directory == "./" {
            String::new()
        } else {
            format!("{}/", directory.trim_end_matches('/'))
        };
        if !pys.is_empty()
            && pys
                .iter()
                .all(|r| r.starts_with(&prefix) && !r[prefix.len()..].contains('/'))
        {
            let mut stems: Vec<String> = pys
                .iter()
                .map(|r| {
                    Path::new(r.as_str())
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|| (*r).clone())
                })
                .collect();
            stems.sort();
            if let Some((argv, discovery_dir)) = incremental(gate_command, &stems) {
                let mut extra = BTreeMap::new();
                extra.insert("PYTHONPATH".to_string(), discovery_dir);
                let ran: Vec<String> = stems
                    .iter()
                    .filter(|s| s.as_str() != "__init__")
                    .cloned()
                    .collect();
                return Build {
                    command: Some(argv),
                    extra_env: extra,
                    tests: ran,
                };
            }
        }
    }
    let modules: Vec<String> = pys
        .iter()
        .map(|r| r.trim_end_matches(".py").replace('/', "."))
        .collect();
    Build {
        command: Some(format!("python3 -m unittest {}", modules.join(" "))),
        extra_env: BTreeMap::new(),
        tests: modules,
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn template_sorts_and_quotes() {
        let out = build(
            &["scripts/tests/b.py".into(), "scripts/tests/a.py".into()],
            Some("python3 -m unittest {tests}"),
            "cargo test",
            None,
        );
        assert_eq!(
            out.command.as_deref(),
            Some("python3 -m unittest scripts/tests/a.py scripts/tests/b.py")
        );
        assert_eq!(out.tests.len(), 2);
    }

    #[test]
    fn template_quotes_spaces() {
        // Pin from TEST-PUBLICAR-PLANTILLA (M-218 keeps the seed file out).
        let out = build(&["a b.py".into()], Some("run {tests}"), "gate", None);
        assert_eq!(out.command.as_deref(), Some("run 'a b.py'"));
    }

    #[test]
    fn discovery_adds_pythonpath() {
        let out = build(
            &["scripts/tests/x.py".into()],
            None,
            "python3 -m unittest discover -s scripts/tests",
            Some("scripts/tests"),
        );
        assert_eq!(out.command.as_deref(), Some("python3 -m unittest x"));
        assert_eq!(
            out.extra_env.get("PYTHONPATH").map(String::as_str),
            Some("scripts/tests")
        );
    }
}
