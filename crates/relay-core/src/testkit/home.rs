//! The single primitive that isolates the process `HOME` for a test.
//!
//! Tests of one binary run in parallel threads sharing one environment, so
//! swapping `HOME` is process-wide. While an [`IsolatedHome`] guard lives,
//! `RUSTUP_HOME` and `CARGO_HOME` are pinned to the real machine values
//! (the set value when present, else the default under the real home):
//! a child `cargo`/`rustup` spawned by a parallel test inherits the fake
//! `HOME`, and without the pin the rustup proxy installs a whole
//! toolchain under it. `USERPROFILE` mirrors the fake home (the Windows
//! home). On drop every variable returns to its captured value, including
//! absence.
#![forbid(unsafe_code)]

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use super::repo::TempDir;
use crate::entorno::Entorno;

/// Serializes every `IsolatedHome` swap in the process.
static HOME_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Variables whose previous values the guard restores on drop.
const VARIABLES: [&str; 4] = ["HOME", "USERPROFILE", "RUSTUP_HOME", "CARGO_HOME"];

/// Isolated `HOME` installed as the process `HOME` for a test: no test may
/// take the real machine slot. Restores every captured variable on drop;
/// holds the shared lock so parallel tests do not race on the environment.
pub struct IsolatedHome {
    _lock: std::sync::MutexGuard<'static, ()>,
    _dir: Option<TempDir>,
    previous: Vec<(&'static str, Option<OsString>)>,
}

impl IsolatedHome {
    /// A fresh tempdir as `HOME`, with the real toolchain dirs pinned.
    #[must_use = "the isolated HOME is restored when the guard drops"]
    pub fn new() -> Self {
        let dir = TempDir::new("home").unwrap_or_else(|e| panic!("isolated HOME tempdir: {e}"));
        Self::install(Some(dir.path().to_path_buf()), Some(dir))
    }

    /// [`Self::new`] plus a machine registry dir holding one heavy slot:
    /// `.agent-relay/config.toml` with `heavy_slots = 1` under the home.
    #[must_use = "the isolated HOME is restored when the guard drops"]
    pub fn with_one_slot() -> Self {
        let guard = Self::new();
        if let Some(home) = guard.path() {
            let registry = home.join(".agent-relay");
            std::fs::create_dir_all(&registry)
                .unwrap_or_else(|e| panic!("isolated registry dir: {e}"));
            std::fs::write(
                registry.join("config.toml"),
                "[resources]\nheavy_slots = 1\n",
            )
            .unwrap_or_else(|e| panic!("isolated registry config: {e}"));
        }
        guard
    }

    /// Pins `AGENT_RELAY_DIR` to `<home>/.agent-relay`, restored on drop
    /// like every other variable. No-op without a home directory.
    #[must_use = "the isolated HOME is restored when the guard drops"]
    pub fn with_registry_dir(mut self) -> Self {
        if let Some(home) = self.path() {
            let registry = home.join(".agent-relay");
            self.previous
                .push(("AGENT_RELAY_DIR", std::env::var_os("AGENT_RELAY_DIR")));
            std::env::set_var("AGENT_RELAY_DIR", registry);
        }
        self
    }

    /// Installs `value` as `HOME` without a tempdir (`None` removes it),
    /// pinning the toolchain dirs like [`Self::new`]. For tests of the
    /// home resolution itself (unset or empty `HOME`).
    #[must_use = "the isolated HOME is restored when the guard drops"]
    pub fn with_home(value: Option<&Path>) -> Self {
        Self::install(value.map(Path::to_path_buf), None)
    }

    /// The installed home, when this guard created a tempdir.
    pub fn path(&self) -> Option<&Path> {
        self._dir.as_ref().map(|dir| dir.path())
    }

    fn install(home: Option<PathBuf>, dir: Option<TempDir>) -> Self {
        let lock = HOME_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let previous: Vec<(&'static str, Option<OsString>)> = VARIABLES
            .iter()
            .map(|name| (*name, std::env::var_os(name)))
            .collect();
        let find = |name: &str| {
            previous
                .iter()
                .find(|(n, _)| *n == name)
                .and_then(|(_, v)| v.clone())
        };
        // The real home, before the swap: the set `HOME` when usable, else
        // the account home the `Entorno` seam resolves without one.
        let real_home = find("HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| crate::entorno::Sistema.var("HOME").map(PathBuf::from));
        let pinned = |name: &str, leaf: &str| -> Option<OsString> {
            find(name)
                .filter(|v| !v.is_empty())
                .or_else(|| real_home.as_ref().map(|h| h.join(leaf).into_os_string()))
        };
        let rustup = pinned("RUSTUP_HOME", ".rustup");
        let cargo = pinned("CARGO_HOME", ".cargo");
        // The static lock above serializes every process-env mutation of
        // these variables in this process.
        match &home {
            Some(path) => {
                std::env::set_var("HOME", path);
                std::env::set_var("USERPROFILE", path);
            }
            None => {
                std::env::remove_var("HOME");
                std::env::remove_var("USERPROFILE");
            }
        }
        if let Some(value) = rustup {
            std::env::set_var("RUSTUP_HOME", value);
        }
        if let Some(value) = cargo {
            std::env::set_var("CARGO_HOME", value);
        }
        Self {
            _lock: lock,
            _dir: dir,
            previous,
        }
    }
}

impl Default for IsolatedHome {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for IsolatedHome {
    fn drop(&mut self) {
        // The guard still holds the lock (field drop order runs this
        // before the fields).
        for (name, value) in self.previous.drain(..).rev() {
            match value {
                Some(value) => std::env::set_var(name, value),
                None => std::env::remove_var(name),
            }
        }
    }
}
