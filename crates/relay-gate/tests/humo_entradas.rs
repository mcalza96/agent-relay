//! Smoke test for the entry registry (REGISTRO-CARGA-ENTRADAS).
//!
//! It runs in the normal suite and the gate always runs it, outside the
//! touched-files selection. It works over the real repo tree, with no
//! doubles, and it finishes in seconds:
//!
//! 1. every `adapters/*/wake.py` imports (would have caught #1398, where a
//!    deleted `focus.py` broke the opencode wake at import; vacuous since
//!    RUST-91B deleted the last one — the drivers are native now);
//! 2. every path in `relay_dist::canonicas::FUENTES` exists in the repo
//!    (would have caught #1404, a stale canonical source);
//! 3. every harness named in `[roles.*]` of `.agent-relay/proyecto.toml`
//!    loads (would have caught #1391, a deleted adapter harness): through
//!    Python `harness.cargar` while the family still ships its `harness.py`
//!    port, through the native `adapter.toml` mark where the family is
//!    native-only (would have caught G-3116, native families failing the
//!    Python-only load).
//!
//! The checks only read the tree and import modules in throwaway
//! interpreters; they never write to it.
#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use relay_rules::capacidades::{constantes_de, firma_toml};

/// The repo tree under test: the real checkout, unless `RELAY_HUMO_ROOT`
/// points at a throwaway copy (only used to replay deletions; the gate never
/// sets it).
fn repo_root() -> PathBuf {
    if let Ok(root) = std::env::var("RELAY_HUMO_ROOT") {
        return PathBuf::from(root);
    }
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn run_python(script: &str, args: &[&Path], cwd: &Path) -> Result<String, String> {
    let output = Command::new("python3")
        .arg("-c")
        .arg(script)
        .args(args)
        .current_dir(cwd)
        .output()
        .map_err(|e| format!("cannot spawn python3 ({e})"))?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).trim().to_string());
    }
    Err(format!(
        "python3 failed: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    ))
}

/// `adapters/<name>` directories carrying a `wake.py`, sorted.
///
/// Empty since RUST-91B (the opencode driver went native; no adapter ships
/// a `wake.py` anymore): the import check below passes vacuously, which is
/// the point — there is nothing left to import.
fn wake_adapters(root: &Path) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    let entries = std::fs::read_dir(root.join("adapters"))
        .map_err(|e| format!("adapters/ unreadable ({e})"))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("adapters/ entry unreadable ({e})"))?;
        if entry
            .file_type()
            .map_err(|e| format!("adapters/ entry type unreadable ({e})"))?
            .is_dir()
            && entry.path().join("wake.py").is_file()
        {
            names.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    names.sort();
    Ok(names)
}

#[test]
fn every_wake_adapter_imports() -> Result<(), String> {
    let root = repo_root();
    let scripts = root.join("scripts");
    for name in wake_adapters(&root)? {
        let dir = root.join("adapters").join(&name);
        run_python(
            "import sys; sys.path.insert(0, sys.argv[2]); sys.path.insert(0, sys.argv[1]); import wake",
            &[dir.as_path(), scripts.as_path()],
            &root,
        )
        .map_err(|e| format!("adapters/{name}/wake.py does not import: {e}"))?;
    }
    Ok(())
}

/// The live items of `relay_dist::canonicas::FUENTES`, read from the source
/// so the test follows the constant instead of shadowing it. Any shape the
/// parser does not recognize is an error, never a silent pass.
fn fuentes() -> Result<Vec<String>, String> {
    const SOURCE: &str = include_str!("../../relay-dist/src/canonicas.rs");
    let marker = "pub const FUENTES";
    let start = SOURCE
        .find(marker)
        .ok_or_else(|| "FUENTES not found in canonicas.rs".to_string())?;
    let after = &SOURCE[start..];
    let assign = after
        .find('=')
        .ok_or_else(|| "FUENTES has no item list".to_string())?;
    let after_assign = &after[assign..];
    let open = after_assign
        .find('[')
        .ok_or_else(|| "FUENTES has no item list".to_string())?;
    let close = after_assign
        .find(']')
        .ok_or_else(|| "FUENTES list never closes".to_string())?;
    let mut items = Vec::new();
    let mut rest = &after_assign[open..close];
    while let Some(q0) = rest.find('"') {
        let tail = &rest[q0 + 1..];
        let Some(q1) = tail.find('"') else {
            return Err("FUENTES has an unterminated string".to_string());
        };
        items.push(tail[..q1].to_string());
        rest = &tail[q1 + 1..];
    }
    if items.is_empty() {
        return Err("FUENTES lists no source".to_string());
    }
    Ok(items)
}

#[test]
fn canonical_sources_exist_in_repo() -> Result<(), String> {
    let root = repo_root();
    let mut missing = Vec::new();
    for rel in fuentes()? {
        if !root.join(&rel).is_file() {
            missing.push(rel);
        }
    }
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "canonical sources missing from the repo: {}",
            missing.join(", ")
        ))
    }
}

/// Every harness named by a `[roles.*]` table carrying `harness`, sorted.
fn role_harnesses(root: &Path) -> Result<Vec<String>, String> {
    let text = std::fs::read_to_string(root.join(".agent-relay/proyecto.toml"))
        .map_err(|e| format!(".agent-relay/proyecto.toml unreadable ({e})"))?;
    let config: toml::Table =
        toml::from_str(&text).map_err(|e| format!(".agent-relay/proyecto.toml invalid ({e})"))?;
    let mut harnesses = BTreeSet::new();
    let roles = config
        .get("roles")
        .and_then(|r| r.as_table())
        .ok_or_else(|| "no [roles.*] in proyecto.toml".to_string())?;
    for (role, table) in roles {
        let Some(name) = table.get("harness").and_then(|h| h.as_str()) else {
            continue;
        };
        if name.is_empty() {
            return Err(format!("[roles.{role}] declares an empty harness"));
        }
        harnesses.insert(name.to_string());
    }
    if harnesses.is_empty() {
        return Err("no [roles.*] names a harness".to_string());
    }
    Ok(harnesses.into_iter().collect())
}

/// Capability matrix of a native-only adapter family, without running it.
///
/// Mirrors `relay_engine::lanzador::elegir::matriz` (private there): the
/// family resolves through its port mark (`adapter.toml`, the same file
/// `relay_dist::entradas::adapter_mark` points at), parsed with
/// `firma_toml`. An empty firm means the mark declares no matrix, so the
/// harness does not load.
fn matriz_nativa(adapters: &Path, puerto: &str, nombre: &str) -> Result<(), String> {
    let mut c = nombre.chars();
    let valido = c.next().is_some_and(|p| p.is_ascii_lowercase())
        && c.all(|x| x.is_ascii_lowercase() || x.is_ascii_digit() || x == '-');
    if !valido {
        return Err(format!("harness invalido '{nombre}'"));
    }
    let ruta = adapters.join(nombre).join("adapter.toml");
    let texto = std::fs::read_to_string(&ruta)
        .map_err(|_| format!("sin puerto para '{nombre}' ({})", ruta.display()))?;
    if firma_toml(&texto, &constantes_de(puerto)).is_empty() {
        return Err(format!("{nombre}: adapter.toml declares no matrix"));
    }
    Ok(())
}

#[test]
fn role_harnesses_load() -> Result<(), String> {
    let root = repo_root();
    let scripts = root.join("scripts");
    let adapters = root.join("adapters");
    // Capability constants for the native matrix: the same source the
    // engine launcher feeds `matriz` (`scripts/harness.py`).
    let puerto = std::fs::read_to_string(scripts.join("harness.py"))
        .map_err(|e| format!("scripts/harness.py unreadable ({e})"))?;
    for name in role_harnesses(&root)? {
        if adapters.join(&name).join("harness.py").is_file() {
            run_python(
                "import sys; sys.path.insert(0, sys.argv[1]); import harness; harness.cargar(sys.argv[2], sys.argv[3])",
                &[scripts.as_path(), adapters.as_path(), Path::new(&name)],
                &root,
            )
            .map_err(|e| format!("harness.cargar(adapters, {name:?}) failed: {e}"))?;
        } else {
            matriz_nativa(&adapters, &puerto, &name)
                .map_err(|e| format!("native harness(adapters, {name:?}) failed: {e}"))?;
        }
    }
    Ok(())
}
