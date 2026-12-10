//! Idle postgres parking of the stale sweep (PY-CUT-SWEEP-R3).
//!
//! Partido de `stale_worktrees.rs` (tope 400/archivo).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::stale_worktrees_cierre::real;

/// `(pid, ppid, command)` rows of the process table.
fn processes() -> Vec<(u32, u32, String)> {
    let out = Command::new("ps")
        .args(["-axo", "pid=,ppid=,command="])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    out.lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let pid: u32 = parts.next()?.parse().ok()?;
            let ppid: u32 = parts.next()?.parse().ok()?;
            Some((pid, ppid, parts.collect::<Vec<_>>().join(" ")))
        })
        .collect()
}

/// `(pg_ctl, datadir)` of every postmaster under `pg_root` with no client
/// and no recent WAL write. No root, no postgres to stop.
fn idle_postgres(pg_root: Option<&str>, older: f64, now: f64) -> Vec<(String, String)> {
    let Some(root) = pg_root.filter(|r| !r.is_empty()) else {
        return Vec::new();
    };
    let procs = processes();
    let prefix = format!(
        "{}{}",
        real(Path::new(root)).display(),
        std::path::MAIN_SEPARATOR
    );
    let mut found = Vec::new();
    for (pid, _, cmd) in &procs {
        let words: Vec<&str> = cmd.split_whitespace().collect();
        let [bin, rest @ ..] = words.as_slice() else {
            continue;
        };
        if Path::new(bin).file_name().and_then(|n| n.to_str()) != Some("postgres") {
            continue;
        }
        let Some(at) = rest.iter().position(|w| *w == "-D") else {
            continue;
        };
        let Some(datadir) = rest.get(at + 1) else {
            continue;
        };
        if !real(Path::new(datadir))
            .display()
            .to_string()
            .starts_with(&prefix)
        {
            continue;
        }
        let clients = procs.iter().any(|(_, ppid, c)| {
            ppid == pid
                && c.starts_with("postgres: ")
                && (c.contains('(') && c.contains(')') || c.contains("[local]"))
        });
        let written = std::fs::read_dir(Path::new(datadir).join("pg_wal"))
            .map(|rd| {
                rd.flatten()
                    .filter_map(|e| e.metadata().ok())
                    .filter_map(|m| m.modified().ok())
                    .filter_map(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs_f64())
                    .fold(0.0, f64::max)
            })
            .unwrap_or(0.0);
        if !clients && (now - written) / 3600.0 >= older {
            let ctl = Path::new(bin)
                .parent()
                .map(|p| p.join("pg_ctl"))
                .unwrap_or_else(|| PathBuf::from("pg_ctl"));
            found.push((ctl.to_string_lossy().into_owned(), (*datadir).to_string()));
        }
    }
    found
}

pub(crate) fn stop_postgres(pg_root: Option<&str>, older: f64, dry: bool, now: f64) -> Vec<String> {
    idle_postgres(pg_root, older, now)
        .into_iter()
        .map(|(ctl, datadir)| {
            if dry {
                return format!("would stop postgres {datadir}");
            }
            let ok = Command::new(&ctl)
                .args(["-D", &datadir, "stop", "-m", "fast", "-w", "-t", "60"])
                .output()
                .is_ok_and(|o| o.status.success());
            if ok {
                format!("stopped postgres {datadir}")
            } else {
                format!("FAILED to stop postgres {datadir}")
            }
        })
        .collect()
}

pub(crate) fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

#[cfg(test)]
mod pruebas_pg {
    use super::*;

    #[test]
    fn idle_postgres_needs_a_root() {
        assert!(idle_postgres(None, 24.0, now_secs()).is_empty());
        assert!(idle_postgres(Some(""), 24.0, now_secs()).is_empty());
    }
}
