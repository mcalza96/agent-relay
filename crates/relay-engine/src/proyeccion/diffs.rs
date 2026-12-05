//! File effects the gather needs from git (D4: CLI `git`, typed outputs).

#![forbid(unsafe_code)]

use std::path::Path;

use relay_git::Git;

/// File effects the gather needs from git (D4: CLI `git`, typed outputs).
pub trait Diffs {
    /// `git diff --name-only --no-renames <rango>` (empty when git fails).
    fn nombres(&self, repo: &str, rango: &str) -> Vec<String>;
    /// Worktree paths of `git status --porcelain` (rename destinations).
    fn trabajo(&self, dir: &str) -> Vec<String>;
    /// `rev-parse --verify <rev>^{commit}` (None when the ref is missing).
    fn revision(&self, repo: &str, rev: &str) -> Option<String>;
    /// Whether `sha` is an ancestor of the remote main (False without git).
    fn en_main(&self, repo: &str, sha: &str) -> bool;
    /// Whether `head` is already merged (`merge-base --is-ancestor`).
    fn ancestro(&self, repo: &str, head: &str, main: &str) -> bool;
    /// `rev-parse --verify origin/main` (None without git).
    fn principal(&self, repo: &str) -> Option<String>;
}

/// The real CLI git.
pub struct CliDiffs;

impl Diffs for CliDiffs {
    fn nombres(&self, repo: &str, rango: &str) -> Vec<String> {
        relay_git::GitCli
            .correr(
                Path::new(repo),
                &["diff", "--name-only", "--no-renames", rango],
            )
            .map(|s| {
                s.lines()
                    .filter_map(|l| {
                        let t = l.trim().trim_matches('"');
                        if t.is_empty() {
                            None
                        } else {
                            Some(t.split(" -> ").last().unwrap_or(t).to_string())
                        }
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn trabajo(&self, dir: &str) -> Vec<String> {
        relay_git::GitCli
            .correr(Path::new(dir), &["status", "--porcelain"])
            .map(|s| {
                s.lines()
                    .filter_map(|l| {
                        let ruta = l.get(3..)?.split(" -> ").last()?.trim().trim_matches('"');
                        if ruta.is_empty() {
                            None
                        } else {
                            Some(ruta.to_string())
                        }
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn revision(&self, repo: &str, rev: &str) -> Option<String> {
        relay_git::GitCli
            .correr(
                Path::new(repo),
                &["rev-parse", "--verify", &format!("{rev}^{{commit}}")],
            )
            .ok()
            .map(|s| s.lines().next().unwrap_or("").trim().to_string())
            .filter(|s| !s.is_empty())
    }

    fn en_main(&self, repo: &str, sha: &str) -> bool {
        relay_git::GitCli
            .correr(
                Path::new(repo),
                &["merge-base", "--is-ancestor", sha, "origin/main"],
            )
            .is_ok()
    }

    fn ancestro(&self, repo: &str, head: &str, main: &str) -> bool {
        relay_git::GitCli
            .correr(
                Path::new(repo),
                &["merge-base", "--is-ancestor", head, main],
            )
            .is_ok()
    }

    fn principal(&self, repo: &str) -> Option<String> {
        relay_git::GitCli
            .correr(Path::new(repo), &["rev-parse", "--verify", "origin/main"])
            .ok()
            .map(|s| s.lines().next().unwrap_or("").trim().to_string())
            .filter(|s| !s.is_empty())
    }
}
