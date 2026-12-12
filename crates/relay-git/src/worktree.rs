//! Terminal worktree maintenance (RUST-53B).
//!
//! Ports `scripts/sweep/stale_worktrees.py`: listing, classifying,
//! conserving and removing the worktrees a finished request left behind.
//! Every `git` run goes through the injected [`Git`] seam (same as
//! [`crate::arbol`]): production runs the CLI, tests script [`FalsoGit`]
//! or use the fixture repos in `relay_core::testkit::git`. The receipt
//! path (dev worktrees with `.delivery` files, `worktree.close`) stays in
//! Python until RUST-64; what moves here is the worktree itself: is it
//! clean, is it old, what branch saves it, and the removal.
//!
//! The conserve commit message is English on purpose (RUST-IDIOMA): the
//! reap line format (`removed <path> (dirty) saved as <branch> <sha8>`)
//! stays byte-identical to the Python output, only the invisible git
//! message changes.

use std::path::{Path, PathBuf};

use crate::{Error, Git};

/// What a non-main worktree holds: the same five states as
/// `stale_worktrees.classify`, without the `MISSING` spelling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Class {
    /// Clean and fully merged into `base`: removable, nothing is lost.
    Removable,
    /// Uncommitted changes (tracked or untracked, never ignored ones).
    Dirty,
    /// Commits outside `base`: the branch survives the removal.
    Ahead(u64),
    /// A process runs with its cwd inside: never touch it.
    InUse,
    /// The directory is gone: prune the registration.
    Missing,
}

impl Class {
    /// Short tag, mirroring the first word of the Python line.
    #[must_use]
    pub fn tag(&self) -> &'static str {
        match self {
            Self::Removable => "removable",
            Self::Dirty => "dirty",
            Self::Ahead(_) => "ahead",
            Self::InUse => "in-use",
            Self::Missing => "missing",
        }
    }
}

/// What the sweep does with a terminal worktree once it is old enough.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Leave it: the message says why (receipt state, liveness, age).
    Keep(String),
    /// Take it: `conserve` says whether to save the state as a branch first.
    Retire {
        /// Save commits plus uncommitted work as `conserva/wt-<name>`.
        conserve: bool,
    },
}

impl Verdict {
    /// Pure decision over receipt state, worktree class and age.
    ///
    /// Mirrors `_barrido_cierre` without executing it: a delivered receipt
    /// that is not integrated is kept (RUST-64 closes it); anything else
    /// terminal and older than `older_hours` is retired, conserving dirty
    /// or ahead work first. Young or non-terminal worktrees are kept.
    #[must_use]
    pub fn decide(
        estado: &str,
        terminal: bool,
        integrated: bool,
        class: &Class,
        hours: f64,
        older_hours: f64,
    ) -> Self {
        if matches!(class, Class::InUse) {
            return Self::Keep("in use".to_string());
        }
        if matches!(class, Class::Missing) {
            return Self::Retire { conserve: false };
        }
        if estado == "delivered" {
            if terminal && integrated {
                return Self::Retire { conserve: false };
            }
            return Self::Keep("delivered receipt not integrated".to_string());
        }
        if !terminal {
            return Self::Keep(format!("{estado} receipt not terminal"));
        }
        if hours < older_hours {
            return Self::Keep(format!("{} activity {:.0} h ago", class.tag(), hours));
        }
        Self::Retire {
            conserve: !matches!(class, Class::Removable),
        }
    }
}

/// Every worktree except the main one, in `worktree list` order.
pub fn list(git: &impl Git, repo: &Path) -> Result<Vec<PathBuf>, Error> {
    let out = git.correr(repo, &["worktree", "list", "--porcelain"])?;
    Ok(out
        .lines()
        .filter_map(|l| l.strip_prefix("worktree "))
        .skip(1)
        .map(PathBuf::from)
        .collect())
}

/// Whether git holds a lock on this worktree.
pub fn locked(git: &(impl Git + ?Sized), repo: &Path, path: &Path) -> Result<bool, Error> {
    let out = git.correr(repo, &["worktree", "list", "--porcelain"])?;
    let target = real(path);
    let mut found = false;
    let mut is_locked = false;
    for line in out.lines() {
        if let Some(rest) = line.strip_prefix("worktree ") {
            found = real(Path::new(rest)) == target;
            is_locked = false;
        } else if found && line.starts_with("locked") {
            is_locked = true;
        } else if found && line.is_empty() {
            break;
        }
    }
    Ok(is_locked)
}

/// Classify one worktree: busy, missing, dirty, ahead or removable.
///
/// `--no-optional-locks` keeps the inspection from refreshing the index,
/// which would count as activity. Ignored files (`:!target/` is not
/// excluded here; the caller passes the exact pathspec) do not count.
pub fn classify(
    git: &impl Git,
    repo: &Path,
    base: &str,
    path: &Path,
    busy: &[PathBuf],
) -> Result<Class, Error> {
    let real_path = real(path);
    if busy.iter().any(|d| {
        let r = real(d);
        r == real_path || r.starts_with(real_path.join(""))
    }) {
        return Ok(Class::InUse);
    }
    if !path.is_dir() {
        return Ok(Class::Missing);
    }
    // Looking must not refresh the index, or it would count as activity.
    let porcelain = git.correr(path, &["--no-optional-locks", "status", "--porcelain"])?;
    if !porcelain.trim().is_empty() {
        return Ok(Class::Dirty);
    }
    let head = git.correr(path, &["rev-parse", "HEAD"])?;
    if git
        .correr(repo, &["merge-base", "--is-ancestor", &head, base])
        .is_err()
    {
        let n: u64 = git
            .correr(repo, &["rev-list", "--count", &format!("{base}..{head}")])?
            .trim()
            .parse()
            .unwrap_or(0);
        return Ok(Class::Ahead(n));
    }
    Ok(Class::Removable)
}

/// Newest mtime of the worktree's HEAD, index and reflog: its last commit,
/// add or checkout. `0.0` when unreadable, like the Python default.
pub fn last_activity(git: &impl Git, path: &Path) -> f64 {
    let gitdir = git
        .correr(path, &["rev-parse", "--absolute-git-dir"])
        .unwrap_or_default();
    if gitdir.is_empty() {
        return 0.0;
    }
    let dir = Path::new(&gitdir);
    ["HEAD", "index", "logs/HEAD"]
        .iter()
        .filter_map(|f| std::fs::metadata(dir.join(f)).ok())
        .filter_map(|m| m.modified().ok())
        .filter_map(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs_f64())
        .fold(0.0, f64::max)
}

/// What `conserve` saved: the branch and the short commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conserved {
    /// `conserva/wt-<name>`, suffixed on collision with another worktree.
    pub branch: String,
    /// Short sha of the saved state.
    pub short: String,
}

/// Save commits, tracked changes and untracked files as `conserva/wt-<name>`.
///
/// Uses the caller-provided scratch `index` as `GIT_INDEX_FILE`, so neither
/// the worktree index nor any other index is touched. `git worktree add
/// <dir> <branch>` brings the worktree back.
pub fn conserve(
    git: &impl Git,
    repo: &Path,
    path: &Path,
    index: &Path,
) -> Result<Conserved, Error> {
    let env = [(
        String::from("GIT_INDEX_FILE"),
        index.to_string_lossy().into_owned(),
    )];
    let env_ref: Vec<(&str, &str)> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    git.correr_con_env(path, &["read-tree", "HEAD"], &env_ref)?;
    git.correr_con_env(path, &["add", "-A"], &env_ref)?;
    let tree = git.correr_con_env(path, &["write-tree"], &env_ref)?;
    let mut commit = git.correr(path, &["rev-parse", "HEAD"])?;
    let head_tree = git.correr(path, &["rev-parse", "HEAD^{tree}"])?;
    if !tree.is_empty() && tree != head_tree {
        commit = git.correr(
            path,
            &[
                "commit-tree",
                &tree,
                "-p",
                &commit,
                "-m",
                &format!(
                    "conserve: {} uncommitted work before removing the worktree",
                    path.file_name().and_then(|n| n.to_str()).unwrap_or("?")
                ),
            ],
        )?;
    }
    if tree.is_empty() || commit.is_empty() {
        return Err(Error::Git {
            args: "write-tree".to_string(),
            detalle: format!("could not save {}", path.display()),
        });
    }
    let mut branch = format!(
        "conserva/wt-{}",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("?")
    );
    let old = git
        .correr(
            repo,
            &[
                "rev-parse",
                "-q",
                "--verify",
                &format!("refs/heads/{branch}"),
            ],
        )
        .unwrap_or_default();
    if !old.is_empty() && old != commit {
        branch.push_str(&format!("-{}", &commit[..8.min(commit.len())]));
    }
    git.correr(repo, &["branch", "-f", &branch, &commit])
        .map_err(|e| Error::Git {
            args: format!("branch -f {branch}"),
            detalle: match e {
                Error::Git { detalle, .. } => detalle,
                other => other.to_string(),
            },
        })?;
    Ok(Conserved {
        branch,
        short: commit[..8.min(commit.len())].to_string(),
    })
}

/// Unlock (best-effort, only when locked) and force-remove the worktree.
/// Takes the trait object so injected-seam callers (`&dyn Git`) reuse this
/// one retirement instead of re-implementing unlock+remove.
pub fn remove(git: &dyn Git, repo: &Path, path: &Path) -> Result<(), Error> {
    if locked(git, repo, path).unwrap_or(false) {
        git.correr(repo, &["worktree", "unlock", &path.to_string_lossy()])?;
    }
    git.correr(
        repo,
        &["worktree", "remove", "--force", &path.to_string_lossy()],
    )?;
    Ok(())
}

/// Prune registrations of gone worktrees; never fails the pass.
pub fn prune(git: &impl Git, repo: &Path) {
    let _ = git.correr(repo, &["worktree", "prune"]);
}

/// Best-effort canonical path: falls back to the input when it does not exist.
fn real(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}
