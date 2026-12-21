//! The tests' `relay` binary: the only constructor that always pins
//! `AGENT_RELAY_DIR` to a test temp dir, so no test run writes to the
//! machine's real registry (`~/.agent-relay`).
//!
//! `crates/relay-core/tests/it/primitivas_unicas.rs` fails if a test asks for
//! the binary (`CARGO_BIN_EXE_relay`) outside this module: use
//! `relay_core::testkit::bin::relay!()`.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::repo::TempDir;

thread_local! {
    /// One registry per test thread: the same for the whole test (two calls
    /// of the same test share state) and a new one for the next. Removed when
    /// the thread ends.
    static TEST_HOME: RefCell<Option<TempDir>> = const { RefCell::new(None) };
}

/// This test's machine registry dir: the `AGENT_RELAY_DIR` its commands
/// receive. Created on first use and removed when the test thread ends.
pub fn test_home() -> PathBuf {
    TEST_HOME.with(|c| {
        let mut c = c.borrow_mut();
        let temp = c.get_or_insert_with(|| {
            TempDir::new("bin").unwrap_or_else(|e| panic!("could not create the test home: {e}"))
        });
        temp.path().to_path_buf()
    })
}

/// The `path` command with `AGENT_RELAY_DIR` in this test's temp dir.
/// `path` is the binary to launch; the [`relay!`](crate::testkit::bin::relay)
/// macro passes this crate's.
pub fn relay(path: impl AsRef<Path>) -> Command {
    let mut cmd = Command::new(path.as_ref());
    cmd.env("AGENT_RELAY_DIR", test_home());
    cmd
}

/// Like [`relay`], reusing a temp dir the test already has (e.g. the one
/// `testkit::repo::Repo::base` hands out): `AGENT_RELAY_DIR` stays at
/// `<base>/.agent-relay`, the same registry a binary with `HOME` at `base`
/// would see.
pub fn relay_in(base: &Path, path: impl AsRef<Path>) -> Command {
    let dir = base.join(".agent-relay");
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    let mut cmd = Command::new(path.as_ref());
    cmd.env("AGENT_RELAY_DIR", dir);
    cmd
}

/// Writes one executable test double named `name` in `dir` and returns
/// its path: the Unix `sh` script (extensionless, made executable) or,
/// on Windows, a `<name>.cmd` batch file. A shebang script is not an
/// executable there — `Command::new(name)` answers `sin-programa` — so
/// every double a test puts on `PATH` (or spawns by path) goes through
/// here with both spellings of the same behaviour.
pub fn write_double(dir: &Path, name: &str, sh: &str, _cmd: &str) -> PathBuf {
    #[cfg(windows)]
    {
        let ruta = dir.join(format!("{name}.cmd"));
        let text = cmd.replace("\r\n", "\n").replace('\n', "\r\n");
        std::fs::write(&ruta, text)
            .unwrap_or_else(|e| panic!("could not write the double {}: {e}", ruta.display()));
        ruta
    }
    #[cfg(not(windows))]
    {
        let ruta = dir.join(name);
        std::fs::write(&ruta, sh)
            .unwrap_or_else(|e| panic!("could not write the double {}: {e}", ruta.display()));
        crate::fs::make_executable(&ruta)
            .unwrap_or_else(|e| panic!("could not chmod the double {}: {e}", ruta.display()));
        ruta
    }
}

/// `PATH` with `dir` first, spelled with the platform separator
/// (`std::env::join_paths`): hand-joining with `:` breaks on Windows,
/// where the separator is `;` and every entry carries a drive colon.
#[must_use]
pub fn path_prepending(dir: &Path) -> String {
    let mut dirs = vec![dir.to_path_buf()];
    if let Some(previous) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&previous));
    }
    let joined = std::env::join_paths(dirs)
        .unwrap_or_else(|e| panic!("could not join PATH with {} first: {e}", dir.display()));
    joined.to_string_lossy().into_owned()
}

/// `path` as a word of a shell phase command: the external spelling
/// ([`crate::fs::ruta_externa`], forward slashes, no verbatim prefix)
/// quoted when the shell needs it ([`crate::texto::citar`]). A bare
/// `display()` in a phase string is mangled by Git Bash on Windows
/// (backslashes are escapes there) and split on spaces everywhere.
#[must_use]
pub fn shell_path(path: &Path) -> String {
    crate::citar(&crate::fs::ruta_externa(path))
}

/// `relay!()`: the `relay` binary command with its machine registry
/// isolated. `relay!(base)`: the same, reusing an existing temp dir.
#[macro_export]
macro_rules! relay_cmd {
    () => {
        $crate::testkit::bin::relay(env!("CARGO_BIN_EXE_relay"))
    };
    ($base:expr) => {
        $crate::testkit::bin::relay_in($base, env!("CARGO_BIN_EXE_relay"))
    };
}

pub use crate::relay_cmd as relay;

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used)]

    use super::{path_prepending, relay, relay_in, shell_path, test_home, write_double};
    use crate::testkit::repo::Repo;

    fn agent_relay_dir(cmd: &std::process::Command) -> Option<String> {
        cmd.get_envs()
            .find(|(k, _)| *k == "AGENT_RELAY_DIR")
            .and_then(|(_, v)| v)
            .map(|v| v.to_string_lossy().into_owned())
    }

    #[test]
    fn two_calls_of_same_test_share_home() {
        assert_eq!(
            test_home(),
            test_home(),
            "the test keeps its registry across calls"
        );
    }

    #[test]
    fn command_always_carries_agent_relay_dir() {
        let cmd = relay("/bin/true");
        assert_eq!(agent_relay_dir(&cmd).as_deref(), test_home().to_str());
    }

    #[test]
    fn a_double_is_written_with_the_platform_spelling() {
        let dir = tempfile::tempdir().unwrap();
        let ruta = write_double(
            dir.path(),
            "doble-ejemplo",
            "#!/bin/sh\necho x\n",
            "@echo off\r\necho x\r\n",
        );
        assert!(ruta.is_file(), "{}", ruta.display());
        #[cfg(windows)]
        assert_eq!(ruta.extension().unwrap(), "cmd", "{}", ruta.display());
        #[cfg(not(windows))]
        {
            assert_eq!(ruta.file_name().unwrap(), "doble-ejemplo");
            assert!(crate::fs::is_executable(&ruta), "{}", ruta.display());
        }
    }

    #[test]
    fn path_prepending_puts_the_dir_first() {
        let dir = tempfile::tempdir().unwrap();
        let joined = path_prepending(dir.path());
        let first = std::env::split_paths(&joined).next().unwrap();
        assert_eq!(first, dir.path());
    }

    #[test]
    fn shell_path_quotes_a_path_with_spaces() {
        let dir = tempfile::tempdir().unwrap();
        let ruta = dir.path().join("con espacio.txt");
        let spelled = shell_path(&ruta);
        assert!(
            spelled.starts_with('\'') && spelled.ends_with('\''),
            "{spelled}"
        );
        assert!(!spelled.contains('\\'), "external spelling: {spelled}");
    }

    #[test]
    fn relay_in_reuses_testkit_repo_tempdir() {
        let repo = Repo::new().unwrap();
        let cmd = relay_in(repo.base(), "/bin/true");
        let expected = repo.base().join(".agent-relay");
        assert_eq!(agent_relay_dir(&cmd).as_deref(), expected.to_str());
        assert!(expected.is_dir(), "the reused registry exists");
    }
}
