use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use relay_git::worktree::{self, Class};
use relay_git::{Git, GitCli};

use super::barrido::reap;
use super::postgres::stop_postgres;
use super::{BASE, OLDER_HOURS};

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

/// Seconds since the epoch, for the reap age math.
pub(crate) fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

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
        let now = now_secs();
        let lines = stop_postgres(opts.pg_root.as_deref(), opts.older, opts.dry, now);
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
        let now = now_secs();
        let mut lines = reap(&opts.repo, &opts.base, &in_use(), opts.older, now, opts.dry);
        lines.extend(stop_postgres(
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
}
