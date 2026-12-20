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

    use super::{relay, relay_in, test_home};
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
    fn relay_in_reuses_testkit_repo_tempdir() {
        let repo = Repo::new().unwrap();
        let cmd = relay_in(repo.base(), "/bin/true");
        let expected = repo.base().join(".agent-relay");
        assert_eq!(agent_relay_dir(&cmd).as_deref(), expected.to_str());
        assert!(expected.is_dir(), "the reused registry exists");
    }
}
