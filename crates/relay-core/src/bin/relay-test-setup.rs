//! Nextest setup binary (TIEMPOS-SIN-TESTS, FLAKY-AVISO-REPETIDO): points
//! every test binary at a scratch machine dir instead of the real
//! `~/.agent-relay` (SETUP-AISLADO-A-TODOS: the filter in
//! `.config/nextest.toml` is `all()`, not a package list).
//!
//! nextest runs this before the matched tests (see `.config/nextest.toml`);
//! the two lines appended to `$NEXTEST_ENV` are inherited by every test
//! process, so every `relay` binary the tests spawn reads
//! `AGENT_RELAY_DIR` from the scratch dir, and `skill_al_dia` exits early
//! under `AGENT_RELAY_TEST_REPO` instead of publishing into a real checkout. A
//! Rust binary (formerly `.config/aislar-maquina.sh`, WIN-SHELL) because
//! nextest execs the setup command directly: no `sh` is needed on any
//! platform, so the setup itself is portable. Tests that pin their own
//! `AGENT_RELAY_DIR` keep their own isolation: an explicit per-command
//! value always wins over this inherited one.

use std::io::Write;
use std::path::PathBuf;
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
    let dir = PathBuf::from(root)
        .join("target")
        .join("tmp")
        .join("agent-relay-tests");
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let env_path = PathBuf::from(&env_file);
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&env_path)
        .map_err(|e| format!("cannot open {}: {e}", env_path.display()))?;
    writeln!(file, "AGENT_RELAY_DIR={}", dir.display())
        .map_err(|e| format!("cannot write {}: {e}", env_path.display()))?;
    writeln!(file, "AGENT_RELAY_TEST_REPO=1")
        .map_err(|e| format!("cannot write {}: {e}", env_path.display()))?;
    Ok(())
}
