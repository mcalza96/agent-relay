//! Nextest setup binary (TIEMPOS-SIN-TESTS, FLAKY-AVISO-REPETIDO): points
//! every test binary at a scratch machine dir instead of the real
//! `~/.agent-relay` (SETUP-AISLADO-A-TODOS: the filter in
//! `.config/nextest.toml` is `all()`, not a package list).
//!
//! nextest runs this before the matched tests (see `.config/nextest.toml`);
//! the lines appended to `$NEXTEST_ENV` are inherited by every test
//! process, so every `relay` binary the tests spawn reads
//! `AGENT_RELAY_DIR` from the scratch dir, and `skill_al_dia` exits early
//! under `AGENT_RELAY_TEST_REPO` instead of publishing into a real checkout.
//! It also appends `GIT_CEILING_DIRECTORIES` over the test scratch dirs
//! (`target/relay-tmp` and `target/tmp`): a test folder without `.git`
//! there must never inherit the developer's real checkout — on
//! 2026-12-22 a `dist_cli::install_*` test did exactly that and renamed
//! the markers of 35 live worktrees. A
//! Rust binary (formerly `.config/aislar-maquina.sh`, WIN-SHELL) because
//! nextest execs the setup command directly: no `sh` is needed on any
//! platform, so the setup itself is portable. Tests that pin their own
//! `AGENT_RELAY_DIR` keep their own isolation: an explicit per-command
//! value always wins over this inherited one.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("relay-test-setup: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let env_file = std::env::var_os("NEXTEST_ENV")
        .filter(|v| !v.is_empty())
        .ok_or_else(|| {
            "NEXTEST_ENV is not set (only nextest setup scripts are given one)".to_string()
        })?;
    let root = std::env::var_os("NEXTEST_WORKSPACE_ROOT")
        .filter(|v| !v.is_empty())
        .ok_or_else(|| "NEXTEST_WORKSPACE_ROOT is not set".to_string())?;
    let root = PathBuf::from(root);
    let dir = root.join("target").join("tmp").join("agent-relay-tests");
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let ceiling = git_ceiling(&root)?;
    let env_path = PathBuf::from(&env_file);
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&env_path)
        .map_err(|e| format!("cannot open {}: {e}", env_path.display()))?;
    writeln!(file, "AGENT_RELAY_DIR={}", dir.display())
        .map_err(|e| format!("cannot write {}: {e}", env_path.display()))?;
    // Blank never wins (`relay_core::entorno::casa_de_entorno`): an inherited
    // canonical house must not beat the scratch dir the tests pin above.
    writeln!(file, "AGENT_RELAY_CASA=")
        .map_err(|e| format!("cannot write {}: {e}", env_path.display()))?;
    writeln!(file, "AGENT_RELAY_TEST_REPO=1")
        .map_err(|e| format!("cannot write {}: {e}", env_path.display()))?;
    writeln!(file, "GIT_CEILING_DIRECTORIES={ceiling}")
        .map_err(|e| format!("cannot write {}: {e}", env_path.display()))?;
    Ok(())
}

/// The `GIT_CEILING_DIRECTORIES` value for the run: whatever the
/// environment already carried, plus the workspace scratch dirs
/// (`target/relay-tmp`, the dev temp dir, and `target/tmp`, this
/// setup's own scratch root). Git compares the ceiling as text against
/// the paths it walks, so each entry goes through
/// [`relay_core::fs::canonical`] (symlinks resolved, the spelling git
/// itself reports), and the list is spelled with
/// [`std::env::join_paths`], the platform list separator (`:` on
/// Unix, `;` on Windows).
fn git_ceiling(root: &Path) -> Result<String, String> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("GIT_CEILING_DIRECTORIES")
        .filter(|v| !v.is_empty())
        .map(|v| std::env::split_paths(&v).collect())
        .unwrap_or_default();
    for rel in ["target/relay-tmp", "target/tmp"] {
        let dir = root.join(rel);
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        let dir = relay_core::fs::canonical(&dir)
            .map_err(|e| format!("cannot canonicalize {}: {e}", dir.display()))?;
        if !dirs.iter().any(|d| relay_core::fs::misma_ruta(d, &dir)) {
            dirs.push(dir);
        }
    }
    std::env::join_paths(dirs)
        .map(|v| v.to_string_lossy().into_owned())
        .map_err(|e| format!("cannot join GIT_CEILING_DIRECTORIES: {e}"))
}
