//! Worktree retirement with process cleanup (RUST-66): processes with cwd
//! under the worktree die (SIGTERM, short grace, SIGKILL) before
//! `git worktree unlock/remove`. Best-effort: failures go to stderr and
//! never block the retirement.

use relay_git::arbol::Git;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// Lists `(pid, cwd)` rows and signals processes.
pub(crate) trait ProcessTable {
    fn list(&self) -> Option<Vec<(u32, PathBuf)>>;
    fn signal(&self, pid: u32, kill: bool) -> bool;
}

/// Production table: `lsof` plus `kill`; this process and its ancestors never
/// show up in the listing.
pub(crate) struct SystemProcesses;

fn run(cmd: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(cmd).args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

impl ProcessTable for SystemProcesses {
    fn list(&self) -> Option<Vec<(u32, PathBuf)>> {
        let mut chain = vec![std::process::id()];
        while let Some(ppid) = run(
            "ps",
            &["-o", "ppid=", "-p", &chain[chain.len() - 1].to_string()],
        )
        .and_then(|s| s.trim().parse::<u32>().ok())
        .filter(|p| *p > 1 && !chain.contains(p))
        {
            chain.push(ppid);
        }
        let (mut rows, mut pid) = (vec![], 0);
        for line in run("lsof", relay_avisos::limpieza::LSOF_CWD)?.lines() {
            match (line.strip_prefix('p'), line.strip_prefix('n')) {
                (Some(id), _) => pid = id.parse().unwrap_or(0),
                (_, Some(dir)) if !chain.contains(&pid) => rows.push((pid, dir.into())),
                _ => {}
            }
        }
        Some(rows)
    }
    fn signal(&self, pid: u32, kill: bool) -> bool {
        run(
            "kill",
            &[if kill { "-KILL" } else { "-TERM" }, &pid.to_string()],
        )
        .is_some()
    }
}

/// Ends processes with cwd under `dir` (SIGTERM, grace, SIGKILL survivors).
pub(crate) fn terminate_inside(dir: &Path, ps: &dyn ProcessTable, grace: Duration) {
    let top = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let inside = || {
        ps.list().map(|rows| {
            let under = rows.into_iter().filter(|(_, cwd)| cwd.starts_with(&top));
            under.map(|(pid, _)| pid).collect::<Vec<_>>()
        })
    };
    let send = |pid, kill| {
        if !ps.signal(pid, kill) {
            eprintln!("warning: signal to {pid} failed");
        }
    };
    let Some(mut pids) = inside().filter(|p| !p.is_empty()) else {
        return;
    };
    pids.iter().for_each(|&p| send(p, false));
    std::thread::sleep(grace);
    let alive = inside().unwrap_or_default();
    pids.retain(|p| alive.contains(p));
    pids.iter().for_each(|&p| send(p, true));
}

/// Removes the worktree (and its own `target/`); `forzado` removes it dirty.
/// A refused plain remove locks it and fails. Processes under `dir` die first.
pub(crate) fn retire_with(
    git: &dyn Git,
    project: &Path,
    dir: &Path,
    forzado: bool,
    ps: &dyn ProcessTable,
) -> Result<(), String> {
    terminate_inside(dir, ps, Duration::from_millis(250));
    let _ = std::fs::remove_dir_all(dir.join("target"));
    if !dir.exists() {
        return Ok(());
    }
    let d = dir.to_string_lossy();
    let _ = git.correr(project, &["worktree", "unlock", &d]);
    let mut args = vec!["worktree", "remove"];
    if forzado {
        args.push("--force");
    }
    args.push(&d);
    git.correr(project, &args).map(|_| ()).map_err(|e| {
        let lock = ["worktree", "lock", "--reason", "cierre incompleto", &d];
        let _ = git.correr(project, &lock);
        e.to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use {relay_git::arbol::FalsoGit, std::cell::RefCell};

    /// Rows, signals seen, `[stubborn, deaf, blind]`: ignores SIGTERM, fails signals, fails to list.
    type Rows = Vec<(u32, PathBuf)>;
    struct Fake(RefCell<Rows>, RefCell<Vec<(u32, bool)>>, [bool; 3]);
    impl ProcessTable for Fake {
        fn list(&self) -> Option<Rows> {
            (!self.2[2]).then(|| self.0.borrow().clone())
        }
        fn signal(&self, pid: u32, kill: bool) -> bool {
            self.1.borrow_mut().push((pid, kill));
            (kill || !self.2[0]).then(|| self.0.borrow_mut().retain(|r| r.0 != pid));
            !self.2[1]
        }
    }
    fn fake(rows: &[(u32, &str)], flags: [bool; 3]) -> Fake {
        let rows = rows.iter().map(|(p, c)| (*p, c.into()));
        Fake(RefCell::new(rows.collect()), RefCell::default(), flags)
    }
    fn retire(remove: Result<&str, &str>, flags: [bool; 3]) -> (Result<(), String>, Fake) {
        let top = std::env::temp_dir().canonicalize().unwrap();
        let ps = fake(&[(7, top.to_str().unwrap())], flags);
        let git = FalsoGit::default().con(&format!("worktree remove {}", top.display()), remove);
        (retire_with(&git, Path::new("/p"), &top, false, &ps), ps)
    }
    #[test]
    fn inside_dies_before_a_failing_remove() {
        let (out, ps) = retire(Err("busy"), [false; 3]);
        assert!(out.is_err() && *ps.1.borrow() == [(7, false)]);
    }
    #[test]
    fn outside_and_lookalike_get_nothing_and_term_survivors_get_sigkill() {
        let rows = [(11, "/wt-dev2"), (12, "/o"), (13, "/wt-dev/i")];
        for stubborn in [false, true] {
            let ps = fake(&rows, [stubborn, false, false]);
            terminate_inside(Path::new("/wt-dev"), &ps, Duration::ZERO);
            assert_eq!(ps.1.borrow().len(), 1 + stubborn as usize);
            assert_eq!(ps.1.borrow().last(), Some(&(13, stubborn)));
        }
    }
    #[test]
    fn own_process_is_never_listed() {
        let rows = SystemProcesses.list().unwrap_or_default();
        assert!(rows.iter().all(|r| r.0 != std::process::id()));
    }
    #[test]
    fn signal_or_listing_failures_and_a_missing_lock_never_block_the_retirement() {
        for flags in [[false, true, false], [false, false, true]] {
            assert!(retire(Ok(""), flags).0.is_ok());
        }
    }
}
