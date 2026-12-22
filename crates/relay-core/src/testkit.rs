//! Shared test double: a single fake clock for the whole crate.
//! One module per side: `repo` builds the tests' git repos (template once
//! per binary and a copy per test) and re-exports the low-level `git`;
//! `github` writes the forge the RETRY-* seeds replay.
#![forbid(unsafe_code)]

pub mod bin;
pub mod github;
pub mod home;
pub mod repo;

pub use home::IsolatedHome;

pub use repo::git;

use crate::entorno::Reloj;
use crate::evento::Instante;

/// Fixed clock: always the same time.
pub struct FakeClock(pub &'static str);

impl Reloj for FakeClock {
    fn ahora(&self) -> Instante {
        // Fixed double time: a bad string reads as the epoch instead of
        // taking the harness down (M-79, no `expect`).
        Instante::nuevo(self.0).unwrap_or_else(|_| Instante::epoca())
    }
}

use crate::entorno::{Criador, Proceso};

/// Fake supervised child: a scheduled `sleep` with no process behind it.
///
/// Liveness is a deadline over the fake clock: the test advances `now`
/// past `deadline` and the child reads as finished, exactly like a `sleep`
/// that ran out. `matar` finishes it at once. Never spawns, never sleeps.
pub struct FakeProcess {
    pid: u32,
    /// Epoch seconds when the fake sleep ends.
    pub deadline: f64,
    /// The test's now; advance it instead of sleeping.
    pub now: f64,
    killed: bool,
}

impl FakeProcess {
    /// A child that runs until killed.
    pub fn new(pid: u32) -> Self {
        Self {
            pid,
            deadline: f64::INFINITY,
            now: 0.0,
            killed: false,
        }
    }

    /// A fake `sleep` ending at `deadline` (epoch seconds of the fake clock).
    pub fn asleep(pid: u32, deadline: f64) -> Self {
        Self {
            pid,
            deadline,
            now: 0.0,
            killed: false,
        }
    }

    /// Advances the fake clock; past `deadline` the child reads as finished.
    pub fn advance(&mut self, now: f64) {
        self.now = now;
    }
}

impl Proceso for FakeProcess {
    fn pid(&self) -> u32 {
        self.pid
    }

    fn viva(&self) -> bool {
        !self.killed && self.now < self.deadline
    }

    fn matar(&mut self) {
        self.killed = true;
    }

    fn fijar_ahora(&mut self, now: f64) {
        self.now = now;
    }
}

/// Fake spawner: hands out `FakeProcess` handles, counts launches.
///
/// Adopting on restart must not launch (criterion 1): the count proves it.
#[derive(Default)]
pub struct FakeSpawner {
    next: u32,
    /// How many children were spawned so far.
    pub launched: u32,
}

impl FakeSpawner {
    /// Spawner yielding pids from `first_pid`.
    pub fn new(first_pid: u32) -> Self {
        Self {
            next: first_pid,
            launched: 0,
        }
    }
}

impl Criador for FakeSpawner {
    type Hijo = FakeProcess;

    fn lanzar(&mut self, _program: &str, _args: &[&str]) -> Result<FakeProcess, String> {
        self.launched += 1;
        let child = FakeProcess::new(self.next);
        self.next += 1;
        Ok(child)
    }
}

/// Removes the suite marker for the body of a test and restores it on drop.
///
/// Nextest's setup exports the marker to every test binary, and a process
/// under it turns real launches into no-ops: a test that asserts what a
/// launch does must not see that branch. Nextest runs one process per test,
/// so removing it here touches nobody else.
pub struct SinSuite {
    anterior: Option<std::ffi::OsString>,
}

impl SinSuite {
    /// Drops the marker until the guard is dropped.
    #[must_use = "the marker is restored when the guard drops"]
    pub fn quitar() -> Self {
        let clave = crate::entorno::SUITE;
        let anterior = std::env::var_os(clave);
        std::env::remove_var(clave);
        Self { anterior }
    }
}

impl Drop for SinSuite {
    fn drop(&mut self) {
        if let Some(v) = &self.anterior {
            std::env::set_var(crate::entorno::SUITE, v);
        }
    }
}

/// The single-integration-binary layout every `autotests = false` crate keeps:
/// one `tests/it/main.rs` binary, so a stray `tests/*.rs` (or a `tests/it/*.rs`
/// without its `mod` line) would silently neither compile nor run.
pub mod layout {
    use std::collections::BTreeSet;
    use std::path::Path;

    fn names(dir: &Path) -> Result<Vec<String>, String> {
        let mut out = Vec::new();
        for entry in
            std::fs::read_dir(dir).map_err(|e| format!("cannot list {}: {e}", dir.display()))?
        {
            let entry =
                entry.map_err(|e| format!("cannot read entry in {}: {e}", dir.display()))?;
            out.push(entry.file_name().to_string_lossy().into_owned());
        }
        out.sort();
        Ok(out)
    }

    fn mod_lines(main_rs: &str) -> BTreeSet<String> {
        main_rs
            .lines()
            .filter_map(|l| l.trim().strip_prefix("mod ")?.strip_suffix(';'))
            .map(|s| s.trim().to_owned())
            .collect()
    }

    /// `Err` names the drift under `tests_dir`: a root `.rs` other than
    /// `standalone` (a binary declared on purpose), a `tests/<dir>/main.rs`
    /// outside `it` (the directory form of a binary), a `tests/it` file
    /// without its `mod` line, or a `mod` line without its file; `fix` is the
    /// command that repairs it.
    pub fn single_binary(tests_dir: &Path, standalone: &[&str], fix: &str) -> Result<(), String> {
        let strays: Vec<String> = names(tests_dir)?
            .into_iter()
            .filter(|n| {
                let binary_dir = n != "it" && tests_dir.join(n).join("main.rs").is_file();
                (n.ends_with(".rs") || binary_dir) && !standalone.contains(&n.as_str())
            })
            .collect();
        if !strays.is_empty() {
            return Err(format!(
                "stray test file(s) at {}: {strays:?}; they are NOT built (autotests = false). \
                 For each stray: move it to tests/it/ and add mod <stem>; to tests/it/main.rs \
                 (or run {fix} to do both).",
                tests_dir.display()
            ));
        }
        let it = tests_dir.join("it");
        let files: BTreeSet<String> = names(&it)?
            .into_iter()
            .filter(|n| n.ends_with(".rs") && n != "main.rs")
            .map(|n| n.trim_end_matches(".rs").to_owned())
            .collect();
        let main_rs = std::fs::read_to_string(it.join("main.rs"))
            .map_err(|e| format!("cannot read {}: {e}", it.join("main.rs").display()))?;
        let declared = mod_lines(&main_rs);
        let missing_mod: Vec<&String> = files.difference(&declared).collect();
        let missing_file: Vec<&String> = declared.difference(&files).collect();
        if missing_mod.is_empty() && missing_file.is_empty() {
            return Ok(());
        }
        Err(format!(
            "tests/it/ layout drift: file(s) without `mod` line: {missing_mod:?}, \
             `mod` line(s) without file: {missing_file:?}; regenerate with: {fix}"
        ))
    }
}
