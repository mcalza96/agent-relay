//! Stale worktree sweep (native `stale_worktrees`, PY-CUT-SWEEP-R2).
//!
//! Stale worktree sweep (native `stale_worktrees`, PY-CUT-SWEEP-R3).
//!
//! Lista cada worktree que dejo un pedido terminado y, con `--reap`, retira
//! los vencidos. El pase de cierre vive en `stale_worktrees_cierre` y el
//! parking de postgres en `stale_worktrees_pg` (tope 400/archivo).

use relay_git::worktree::{self, Class};
use relay_git::{Git, GitCli};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::stale_worktrees_cierre::real;
use std::process::Command;

/// Short ref the sweep compares against (`core/main.py REMOTO`).
pub(crate) const REMOTE: &str = "origin/main";
/// Default `--base` (`core/main.py NOMBRE`).
const BASE: &str = "main";
/// Default `--older-than` hours, reused by the wake pass.
const OLDER_HOURS: f64 = 24.0;
/// Final receipts: a terminal order with no launch entry still ends here.
pub(crate) const FINAL_STATES: &[&str] = &["closed", "discarded", "superseded", "dropped"];

/// Command line: `stale_worktrees [repo] [--base B] [--reap]
/// [--older-than H] [--pg-root DIR] [--dry-run] [--solo-postgres]`.
struct Args {
    repo: String,
    base: String,
    reap: bool,
    older: f64,
    pg_root: Option<String>,
    dry: bool,
    solo_postgres: bool,
}

fn usage() -> i32 {
    eprintln!(
        "usage: relay stale_worktrees [repo] [--base B] [--reap] \
         [--older-than H] [--pg-root DIR] [--dry-run] [--solo-postgres]"
    );
    2
}

fn parse(args: &[String]) -> Option<Args> {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "List the git worktrees a finished request left behind, or reap them.\n\
             \n\
             usage: relay stale_worktrees [repo] [--base B] [--reap] \
             [--older-than H] [--pg-root DIR] [--dry-run] [--solo-postgres]\n\
             \n\
             --solo-postgres stops idle agent postgres under --pg-root without\n\
             touching worktrees (no repo needed): the adapter-shim entry point."
        );
        std::process::exit(0);
    }
    let mut rest = Vec::new();
    let mut older: Option<f64> = None;
    let mut pg_root: Option<String> = None;
    let mut reap = false;
    let mut dry = false;
    let mut solo_postgres = false;
    let mut base = BASE.to_string();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--reap" => reap = true,
            "--dry-run" => dry = true,
            "--solo-postgres" => solo_postgres = true,
            "--base" => {
                i += 1;
                base = args.get(i)?.clone();
            }
            "--older-than" => {
                i += 1;
                older = Some(args.get(i)?.parse().ok()?);
            }
            "--pg-root" => {
                i += 1;
                pg_root = Some(args.get(i)?.clone());
            }
            a if a.starts_with('-') => return None,
            a => rest.push(a.to_string()),
        }
        i += 1;
    }
    if rest.len() > 1 {
        return None;
    }
    Some(Args {
        repo: rest.first().cloned().unwrap_or_else(|| ".".to_string()),
        base,
        reap,
        older: older.unwrap_or(OLDER_HOURS),
        pg_root,
        dry,
        solo_postgres,
    })
}

/// Directories some process has as its cwd (`lsof -a -d cwd -Fn`).
fn in_use() -> BTreeSet<PathBuf> {
    let out = Command::new("lsof")
        .args(["-a", "-d", "cwd", "-Fn"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    out.lines()
        .filter_map(|l| l.strip_prefix('n'))
        .map(PathBuf::from)
        .collect()
}

/// One-line state of a worktree, same spelling as the Python list mode.
pub(crate) fn describe(class: &Class, base: &str) -> String {
    match class {
        Class::Removable => "REMOVABLE".to_string(),
        Class::Dirty => "DIRTY".to_string(),
        Class::Ahead(n) => format!("AHEAD    ({n} commits outside {base})"),
        Class::InUse => "IN USE".to_string(),
        Class::Missing => "MISSING  (run `git worktree prune`)".to_string(),
    }
}

/// `<gestion>/inbox` maps to `<gestion>`; any other root maps to itself.
pub(crate) fn gestion_of(root: &Path) -> PathBuf {
    let abs = real(root);
    if abs.file_name().is_some_and(|n| n == "inbox") {
        abs.parent().map(Path::to_path_buf).unwrap_or(abs)
    } else {
        abs
    }
}

/// Launch-log entries (`<gestion>/inbox/.lanzar/log`, one JSON object per
/// line; a broken line is skipped, like the Python reader).
pub(crate) fn launch_records(root: &Path) -> Vec<serde_json::Value> {
    let path = gestion_of(root).join("inbox/.lanzar/log");
    std::fs::read_to_string(&path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l.trim()).ok())
        .filter(serde_json::Value::is_object)
        .collect()
}

/// Receipts by order id (`root/.lanzar/*.delivery`, live or archived).
pub(crate) fn receipts(root: &Path) -> BTreeMap<String, serde_json::Value> {
    relay_engine::resuelto_io::recibos_de(root)
        .into_iter()
        .collect()
}

/// Whether the order session shows busy in the opencode store.
///
/// `None` on an unreadable store: unknown, never a removal reason.
pub(crate) fn session_busy(session: &str) -> Option<bool> {
    let db = std::env::var("OPENCODE_DB").unwrap_or_else(|_| {
        let home = std::env::var("HOME").unwrap_or_default();
        format!("{home}/.local/share/opencode/opencode.db")
    });
    let conn = rusqlite::Connection::open_with_flags(
        Path::new(&db),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .ok()?;
    conn.query_row(
        "select time_busy, time_idle from session_v2 where id = ?1",
        [session],
        |row| {
            let busy: i64 = row.get(0).unwrap_or(0);
            let idle: i64 = row.get(1).unwrap_or(0);
            Ok(busy > idle)
        },
    )
    .ok()
}
/// Live-order reader shared with `skill_al_dia` (tope 400/archivo).
pub(crate) use crate::stale_worktrees_orden::order_alive;

/// List mode: one line per worktree; exit 1 when something is removable.
fn list_mode(repo: &str, base: &str, busy: &BTreeSet<PathBuf>) -> i32 {
    let git = GitCli;
    let busy_list: Vec<PathBuf> = busy.iter().cloned().collect();
    let mut removable = 0;
    for path in worktree::list(&git, Path::new(repo)).unwrap_or_default() {
        let class = worktree::classify(&git, Path::new(repo), base, &path, &busy_list)
            .unwrap_or(Class::Missing);
        if class == Class::Removable {
            removable += 1;
        }
        println!("{:<10} {}", describe(&class, base), path.display());
    }
    if removable > 0 {
        println!("{removable} removable: git -C {repo} worktree remove <path> (branches stay)");
        1
    } else {
        0
    }
}

pub fn run(args: &[String]) -> i32 {
    let Some(opts) = parse(args) else {
        return usage();
    };
    if opts.solo_postgres {
        let now = crate::stale_worktrees_pg::now_secs();
        let lines = crate::stale_worktrees_pg::stop_postgres(
            opts.pg_root.as_deref(),
            opts.older,
            opts.dry,
            now,
        );
        if lines.iter().all(|l| l.trim().is_empty()) {
            println!("nothing to reap");
        } else {
            println!("{}", lines.join("\n"));
        }
        return 0;
    }
    if GitCli
        .correr(
            Path::new(&opts.repo),
            &["rev-parse", "--verify", "-q", &opts.base],
        )
        .map(|s| s.trim().is_empty())
        .unwrap_or(true)
    {
        eprintln!(
            "error: {} is not a git repo with a branch {:?}",
            opts.repo, opts.base
        );
        return 2;
    }
    if opts.reap {
        let now = crate::stale_worktrees_pg::now_secs();
        let mut lines = crate::stale_worktrees_cierre::reap(
            &opts.repo,
            &opts.base,
            &in_use(),
            opts.older,
            now,
            opts.dry,
        );
        lines.extend(crate::stale_worktrees_pg::stop_postgres(
            opts.pg_root.as_deref(),
            opts.older,
            opts.dry,
            now,
        ));
        if lines.iter().all(|l| l.trim().is_empty()) {
            println!("nothing to reap");
        } else {
            println!("{}", lines.join("\n"));
        }
        return 0;
    }
    list_mode(&opts.repo, &opts.base, &in_use())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_list_defaults() {
        let opts = parse(&[]).expect("empty args parse");
        assert_eq!(opts.repo, ".");
        assert_eq!(opts.base, "main");
        assert!(!opts.reap && !opts.dry && !opts.solo_postgres);
        assert_eq!(opts.older, OLDER_HOURS);
        assert!(opts.pg_root.is_none());
    }

    #[test]
    fn parses_reap_flags() {
        let opts = parse(
            &[
                "/repo",
                "--base",
                "main",
                "--reap",
                "--older-than",
                "48",
                "--dry-run",
            ]
            .iter()
            .map(|s| (*s).to_string())
            .collect::<Vec<_>>(),
        )
        .expect("reap args parse");
        assert_eq!(opts.repo, "/repo");
        assert!(opts.reap && opts.dry);
        assert_eq!(opts.older, 48.0);
    }

    #[test]
    fn rejects_unknown_flags() {
        assert!(parse(&["--reap-all".to_string()]).is_none());
        assert!(parse(&["a".to_string(), "b".to_string()]).is_none());
    }

    #[test]
    fn parses_solo_postgres() {
        let opts = parse(
            &[
                "--solo-postgres",
                "--pg-root",
                "/tmp/pg",
                "--older-than",
                "48",
            ]
            .iter()
            .map(|s| (*s).to_string())
            .collect::<Vec<_>>(),
        )
        .expect("solo-postgres args parse");
        assert!(opts.solo_postgres);
        assert!(!opts.reap);
        assert_eq!(opts.pg_root.as_deref(), Some("/tmp/pg"));
        assert_eq!(opts.older, 48.0);
    }

    #[test]
    fn describe_spelling_matches_python() {
        assert_eq!(describe(&Class::Removable, "main"), "REMOVABLE");
        assert_eq!(describe(&Class::Dirty, "main"), "DIRTY");
        assert_eq!(
            describe(&Class::Ahead(3), "main"),
            "AHEAD    (3 commits outside main)"
        );
        assert_eq!(describe(&Class::InUse, "main"), "IN USE");
        assert!(describe(&Class::Missing, "main").starts_with("MISSING"));
    }

    #[test]
    fn terminal_orders_end() {
        assert!(FINAL_STATES.contains(&"closed"));
        assert!(!FINAL_STATES.contains(&"delivered"));
    }
}
