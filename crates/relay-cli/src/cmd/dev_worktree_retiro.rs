//! Worktree retirement with process cleanup (RUST-66): processes with cwd
//! under the worktree die (SIGTERM, short grace, SIGKILL) before
//! `git worktree unlock/remove`. Best-effort: failures go to stderr and
//! never block the retirement.

use relay_git::arbol::Git;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// Lists processes by cwd and signals them.
pub(crate) trait ProcessTable {
    fn list(&self) -> Option<Vec<(u32, PathBuf)>>;
    fn signal(&self, pid: u32, kill: bool) -> bool;
    fn shield(&self) -> HashSet<u32>;
}

/// Production table: `lsof` plus `kill`.
pub(crate) struct SystemProcesses;

impl ProcessTable for SystemProcesses {
    fn list(&self) -> Option<Vec<(u32, PathBuf)>> {
        let out = Command::new("lsof")
            .args(["-a", "-d", "cwd", "-Fpn"])
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let (mut rows, mut pid) = (Vec::new(), 0);
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            if let Some(id) = line.strip_prefix('p') {
                pid = id.parse().unwrap_or(pid);
            } else if let Some(dir) = line.strip_prefix('n') {
                if pid != 0 {
                    rows.push((pid, dir.into()));
                }
            }
        }
        Some(rows)
    }
    fn signal(&self, pid: u32, kill: bool) -> bool {
        let flag = if kill { "-KILL" } else { "-TERM" };
        let done = Command::new("kill").args([flag, &pid.to_string()]).output();
        done.is_ok_and(|o| o.status.success())
    }
    fn shield(&self) -> HashSet<u32> {
        let me = std::process::id();
        let mut chain = HashSet::from([me]);
        if let Ok(ps) = Command::new("ps").args(["-A", "-o", "pid=,ppid="]).output() {
            let mut parent: HashMap<u32, u32> = HashMap::new();
            for (p, q) in String::from_utf8_lossy(&ps.stdout).lines().filter_map(|l| {
                let mut c = l.split_whitespace();
                Some((c.next()?.parse().ok()?, c.next()?.parse().ok()?))
            }) {
                parent.insert(p, q);
            }
            let mut pid = me;
            while let Some(&pp) = parent.get(&pid) {
                if pp <= 1 || !chain.insert(pp) {
                    break;
                }
                pid = pp;
            }
        }
        chain
    }
}

/// Ends processes with cwd under `dir` (SIGTERM, grace, SIGKILL survivors).
pub(crate) fn terminate_inside(dir: &Path, ps: &dyn ProcessTable, grace: Duration) {
    let top = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let inside = |rows: Vec<(u32, PathBuf)>| {
        let safe = ps.shield();
        rows.into_iter()
            .filter(|(p, c)| !safe.contains(p) && c.starts_with(&top))
            .map(|(p, _)| p)
            .collect::<Vec<_>>()
    };
    let Some(rows) = ps.list() else {
        return eprintln!("warning: process listing failed for {}", dir.display());
    };
    let mut targets = inside(rows);
    if targets.is_empty() {
        return;
    }
    for pid in &targets {
        if !ps.signal(*pid, false) {
            eprintln!("warning: SIGTERM to {pid} failed");
        }
    }
    std::thread::sleep(grace);
    let alive: HashSet<u32> = inside(ps.list().unwrap_or_default()).into_iter().collect();
    targets.retain(|pid| alive.contains(pid));
    for pid in &targets {
        if !ps.signal(*pid, true) {
            eprintln!("warning: SIGKILL to {pid} failed");
        }
    }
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
        let _ = git.correr(
            project,
            &["worktree", "lock", "--reason", "cierre incompleto", &d],
        );
        e.to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use relay_git::arbol::FalsoGit;
    use std::cell::RefCell;

    struct Fake {
        table: RefCell<Vec<(u32, PathBuf)>>,
        seen: RefCell<Vec<(u32, bool)>>,
        mode: u8,
        shielded: u32,
    }
    impl Fake {
        fn new(rows: &[(&str, u32)], mode: u8, shielded: u32) -> Self {
            let table: Vec<(u32, PathBuf)> =
                rows.iter().map(|(c, p)| (*p, PathBuf::from(c))).collect();
            Self {
                table: RefCell::new(table),
                seen: RefCell::new(vec![]),
                mode,
                shielded,
            }
        }
    }
    impl ProcessTable for Fake {
        fn list(&self) -> Option<Vec<(u32, PathBuf)>> {
            (self.mode & 4 == 0).then(|| self.table.borrow().clone())
        }
        fn signal(&self, pid: u32, kill: bool) -> bool {
            self.seen.borrow_mut().push((pid, kill));
            if self.mode & 2 != 0 {
                return false;
            }
            if kill || self.mode & 1 == 0 {
                self.table.borrow_mut().retain(|r| r.0 != pid);
            }
            true
        }
        fn shield(&self) -> HashSet<u32> {
            HashSet::from([self.shielded])
        }
    }

    #[test]
    fn inside_dies_before_a_failing_remove() {
        let top = std::env::temp_dir().canonicalize().unwrap();
        let ps = Fake::new(&[(top.to_str().unwrap(), 7)], 0, 0);
        let git =
            FalsoGit::default().con(&format!("worktree remove {}", top.display()), Err("busy"));
        let out = retire_with(&git, Path::new("/p"), &top, false, &ps);
        assert!(out.is_err() && ps.seen.borrow().contains(&(7, false)));
    }
    #[test]
    fn outside_and_lookalike_prefixes_are_left_alone() {
        let ps = Fake::new(&[("/wt-dev2", 11), ("/o", 12), ("/wt-dev/i", 13)], 0, 0);
        terminate_inside(Path::new("/wt-dev"), &ps, Duration::ZERO);
        assert_eq!(*ps.seen.borrow(), [(13, false)]);
    }
    #[test]
    fn shielded_processes_are_left_alone() {
        let ps = Fake::new(&[("/wt/in", 21), ("/wt/in", 22)], 0, 21);
        terminate_inside(Path::new("/wt"), &ps, Duration::ZERO);
        assert_eq!(*ps.seen.borrow(), [(22, false)]);
        assert!(SystemProcesses.shield().contains(&std::process::id()));
    }
    #[test]
    fn term_survivors_get_sigkill() {
        let ps = Fake::new(&[("/wt/in", 31)], 1, 0);
        terminate_inside(Path::new("/wt"), &ps, Duration::ZERO);
        assert_eq!(*ps.seen.borrow(), [(31, false), (31, true)]);
    }
    #[test]
    fn listing_or_signal_failure_never_blocks_retirement() {
        let top = std::env::temp_dir().canonicalize().unwrap();
        let deaf = Fake::new(&[(top.to_str().unwrap(), 41)], 2, 0);
        let git = FalsoGit::default().con(&format!("worktree remove {}", top.display()), Ok(""));
        assert!(retire_with(&git, Path::new("/p"), &top, false, &deaf).is_ok());
        let blind = Fake::new(&[], 4, 0);
        let git2 = FalsoGit::default().con(&format!("worktree remove {}", top.display()), Ok(""));
        assert!(retire_with(&git2, Path::new("/p"), &top, false, &blind).is_ok());
    }
    #[test]
    fn unlocked_worktrees_retire_anyway() {
        let top = std::env::temp_dir().canonicalize().unwrap();
        let git = FalsoGit::default()
            .con(
                &format!("worktree unlock {}", top.display()),
                Err("is not locked"),
            )
            .con(&format!("worktree remove {}", top.display()), Ok(""));
        assert!(retire_with(&git, Path::new("/p"), &top, false, &Fake::new(&[], 0, 0)).is_ok());
    }
}
