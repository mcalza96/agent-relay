//! Asked-for update of a git clone of the skill (`relay update` on a clone):
//! fetch, fast-forward to `origin/main`, compile, sign and swap `bin/relay`.
//!
//! Unlike the per-command gate, somebody is waiting on this run: it takes
//! `origin/main` without a gate verdict, it answers on the terminal instead
//! of mailing the supervisor, and it refuses a clone holding work of its own
//! before anything changes. The advance itself (rollback included) is the
//! one `skill_al_dia` uses.

use std::path::Path;

use super::puerta::{dir_git, git, EXPECTED_BRANCH};
use super::sincronizar::{advance_skill, binary_head, recompile, take_lock};

/// Ref the clone follows.
const REMOTE: &str = "origin/main";

/// Lines of state a refusal lists before summing up the rest.
const LISTED: usize = 10;

/// Heads before and after an update (equal when only the binary was behind).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Advance {
    pub from: String,
    pub to: String,
}

/// `git -C <skill> <args>` ready to paste in a shell.
fn command(skill: &str, args: &str) -> String {
    format!("git -C {} {args}", relay_core::citar(skill))
}

/// The first [`LISTED`] lines of `text`, indented, plus how many are left.
fn listed(text: &str) -> String {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let mut out: Vec<String> = lines
        .iter()
        .take(LISTED)
        .map(|line| format!("  {line}"))
        .collect();
    if lines.len() > LISTED {
        out.push(format!("  … and {} more", lines.len() - LISTED));
    }
    out.join("\n")
}

/// Refuses a clone on another branch or with uncommitted files, naming the
/// state and the commands that keep the work.
fn refuse_local_work(skill: &str) -> Result<(), String> {
    let changes = git(skill, &["status", "--porcelain"])?;
    if !changes.is_empty() {
        return Err(format!(
            "{skill} has uncommitted changes; nothing changed:\n{}\n\
             put them aside, update, and bring them back:\n  {}\n  relay update\n  {}",
            listed(&changes),
            command(skill, "stash push --include-untracked"),
            command(skill, "stash pop"),
        ));
    }
    let branch = git(skill, &["rev-parse", "--abbrev-ref", "HEAD"])?;
    if branch != EXPECTED_BRANCH {
        let place = if branch == "HEAD" {
            "a detached HEAD (a tag or a loose commit)".to_string()
        } else {
            format!("branch {branch}")
        };
        return Err(format!(
            "{skill} is on {place}, not on {EXPECTED_BRANCH}; nothing changed. \
             Go back to {EXPECTED_BRANCH} and run `relay update` again:\n  {}",
            command(skill, &format!("switch {EXPECTED_BRANCH}")),
        ));
    }
    Ok(())
}

/// Refuses commits that `origin/main` does not have.
fn refuse_own_commits(skill: &str) -> Result<(), String> {
    let own = git(skill, &["log", "--oneline", &format!("{REMOTE}..HEAD")])?;
    if own.is_empty() {
        return Ok(());
    }
    Err(format!(
        "{skill} has {} commit(s) that {REMOTE} does not have; nothing changed:\n{}\n\
         keep them on a branch, return {EXPECTED_BRANCH} to {REMOTE} and run \
         `relay update` again:\n  {} && {}",
        own.lines().count(),
        listed(&own),
        command(skill, "branch my-commits"),
        command(skill, &format!("reset --keep {REMOTE}")),
    ))
}

/// Brings the clone at `skill` to `origin/main` with a binary built from
/// that very head. An error means the previous binary is still in place.
pub(crate) fn update(skill: &Path) -> Result<Advance, String> {
    let skill = &skill.to_string_lossy().into_owned();
    if dir_git(skill).is_none() {
        return Err(format!("{skill} is not a git clone; nothing changed"));
    }
    let _held = take_lock(skill).ok_or_else(|| {
        format!("another update of {skill} is still running; nothing changed, try again later")
    })?;
    refuse_local_work(skill)?;
    git(skill, &["fetch", "origin", EXPECTED_BRANCH])
        .map_err(|e| format!("cannot fetch {REMOTE} ({e}); nothing changed"))?;
    refuse_own_commits(skill)?;
    let from = git(skill, &["rev-parse", "HEAD"])?;
    let target = git(skill, &["rev-parse", REMOTE])?;
    // Somebody waits on this run: build at normal priority.
    relay_dist::firma::sin_nice();
    let failed = |e: String| {
        let head = git(skill, &["rev-parse", "HEAD"]).unwrap_or_else(|e| e);
        format!(
            "cannot build {target} ({e}); the previous binary is still in place and the \
             clone is at {head}"
        )
    };
    if from != target {
        println!("update: building {target}; do not edit {skill} until it ends");
        advance_skill(skill, &target).map_err(failed)?;
    }
    // A clone moved by hand (`git pull`) or a merge without Rust changes
    // leaves a binary of another head: rebuild it here.
    if binary_head(skill).as_deref() != Some(target.as_str()) {
        println!("update: bin/relay is not built from {target}; building it");
        recompile(skill).map_err(failed)?;
    }
    match binary_head(skill) {
        Some(head) if head == target => Ok(Advance { from, to: target }),
        other => Err(format!(
            "bin/relay declares {} after the build, not {target}",
            other.as_deref().unwrap_or("no commit")
        )),
    }
}

/// What `--check` compares, asking the remote without moving any ref.
pub(crate) fn heads(skill: &Path) -> Result<(Option<String>, String), String> {
    let skill = &skill.to_string_lossy().into_owned();
    let answer = git(skill, &["ls-remote", "origin", "refs/heads/main"])
        .map_err(|e| format!("cannot read {REMOTE} ({e})"))?;
    let remote = answer
        .split_whitespace()
        .next()
        .ok_or_else(|| format!("the remote of {skill} has no {EXPECTED_BRANCH}"))?;
    Ok((binary_head(skill), remote.to_string()))
}
