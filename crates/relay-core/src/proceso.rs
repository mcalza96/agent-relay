//! Detached child launch without zombies.
//!
//! The callers that wake another `relay` (watchers, drainers, consumers)
//! used to `spawn()` and drop the [`Child`]: the child stayed `<defunct>`
//! until the motor itself exited. [`soltar`] hands the child to a thread
//! that waits for it, so the kernel reaps it right away. The launch stays
//! detached (the caller already sets its stdio and process group); only
//! the wait moves to the background. No `SIGCHLD` disposition is touched:
//! ignoring it would break callers that wait on their own child.

use std::io;
use std::process::Command;

/// Spawns `cmd` detached and returns the child pid.
///
/// A thread takes the [`Child`](std::process::Child) and waits for it, so
/// a finished child never lingers as a zombie. The caller keeps owning the
/// launch policy (stdio, process group, environment); this only owns the
/// wait.
pub fn soltar(cmd: &mut Command) -> io::Result<u32> {
    let mut hijo = cmd.spawn()?;
    let pid = hijo.id();
    std::thread::spawn(move || {
        let _ = hijo.wait();
    });
    Ok(pid)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::soltar;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    /// Whether `pid` still exists (`kill -0` semantics through the `kill`
    /// binary, so this needs no extra dependency).
    fn vivo(pid: u32) -> bool {
        Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|estado| estado.success())
    }

    #[test]
    fn reaps_the_finished_child() {
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", "exit 0"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let pid = soltar(&mut cmd).expect("spawn sh");
        assert!(pid > 0, "a detached child has a pid");
        let tope = Instant::now() + Duration::from_secs(2);
        while vivo(pid) {
            assert!(
                Instant::now() < tope,
                "child {pid} still around after 2s: zombie"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn reports_a_missing_binary() {
        let mut cmd = Command::new("/no/such/relay-fake-proceso");
        assert!(
            soltar(&mut cmd).is_err(),
            "a missing binary is an error, not a pid"
        );
    }
}
