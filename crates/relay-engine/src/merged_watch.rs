//! Merged-PR watcher (RUST-63): an engine job that polls GitHub with a call
//! budget and a backoff, and reports `Merged { sha }`.
//!
//! The decision is pure over an injected view: the forge is a trait
//! ([`Forge`]) and the confirming `git` is the shared one (`relay_git::Git`,
//! with its `FalsoGit` double). Production wires them in [`op_watch_merged`],
//! the bridge op behind `worktree/merged_pr.py`.
#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use relay_core::ids::{NumeroPr, PedidoId, Sha};
use relay_core::GitHub;
use relay_git::{GhCli, Git, GitCli};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use thiserror::Error;

/// `gh` calls per pass: with the forge double, 100 open PRs cost at most one
/// call per PR (criterion 1).
pub const QUERY_BUDGET: usize = 100;

/// Silent ticks after a transient failure (exhausted `gh` quota, GH-CUOTA):
/// the pass stops and does not query again until the backoff elapses.
pub const TRANSIENT_BACKOFF: u64 = 5;

/// PR state as GitHub reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrState {
    /// Open against its base.
    Open,
    /// Merged into its base.
    Merged,
    /// Closed without merge.
    Closed,
}

impl PrState {
    /// Parses the `state` of `gh pr view` (`OPEN`, `MERGED`, `CLOSED`);
    /// anything else is doubt (`None`).
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "OPEN" => Some(Self::Open),
            "MERGED" => Some(Self::Merged),
            "CLOSED" => Some(Self::Closed),
            _ => None,
        }
    }
}

/// Minimal view of a PR for the verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrView {
    /// Observed state.
    pub state: PrState,
    /// Observed head sha.
    pub head: String,
    /// Merge commit oid, absent when GitHub does not report it.
    pub merge_commit: Option<String>,
}

impl PrView {
    /// Builds the view from a `gh pr view --json state,headRefOid,mergeCommit`
    /// object; an odd shape is doubt (`None`).
    #[must_use]
    pub fn from_pr_view(value: &Value) -> Option<Self> {
        let map = value.as_object()?;
        let state = PrState::parse(map.get("state")?.as_str()?)?;
        let head = map.get("headRefOid")?.as_str()?.to_string();
        let merge_commit = map
            .get("mergeCommit")
            .and_then(Value::as_object)
            .and_then(|m| m.get("oid"))
            .and_then(Value::as_str)
            .map(str::to_string);
        Some(Self {
            state,
            head,
            merge_commit,
        })
    }

    /// Builds the view from a REST `repos/{repo}/pulls/{n}` object; an odd
    /// shape or an invalid head sha is doubt (`None`).
    #[must_use]
    pub fn from_rest(value: &Value) -> Option<Self> {
        let map = value.as_object()?;
        let merged = map.get("merged").and_then(Value::as_bool).unwrap_or(false);
        let raw = map.get("state").and_then(Value::as_str)?;
        let state = if merged {
            PrState::Merged
        } else {
            match raw {
                "open" => PrState::Open,
                "closed" => PrState::Closed,
                _ => return None,
            }
        };
        let head = map.get("head")?.get("sha")?.as_str()?;
        if Sha::nuevo(head.to_string()).is_err() {
            return None;
        }
        let merge_commit = map
            .get("merge_commit_sha")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| {
                map.get("mergeCommit")?
                    .as_object()?
                    .get("oid")?
                    .as_str()
                    .map(str::to_string)
            });
        Some(Self {
            state,
            head: head.to_string(),
            merge_commit,
        })
    }
}

/// What failed while querying the forge.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ForgeError {
    /// Exhausted quota or network down: the pass stops and retries after the
    /// backoff (GH-CUOTA).
    #[error("transient forge error: {0}")]
    Transient(String),
    /// Unreadable answer: fail-closed for that PR only; the pass goes on.
    #[error("hard forge error: {0}")]
    Hard(String),
}

/// Forge port: one view per PR and pass.
pub trait Forge {
    /// Observed view of the PR; the double counts every call (criterion 1).
    fn view(&mut self, pr: NumeroPr) -> Result<PrView, ForgeError>;
}

/// A watched delivery: its registered PR and the heads that authorize the
/// close (the delivered head and the registered `pr_head`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Watched {
    /// Request that owns the delivery.
    pub request: PedidoId,
    /// Registered PR of the delivery.
    pub pr: NumeroPr,
    /// Known heads that authorize the merge.
    pub heads: Vec<Sha>,
    /// Repo where the ancestry is confirmed (`fetch` + `merge-base`).
    pub repo: PathBuf,
}

/// Detection: the PR reached main with a known head.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Merged {
    /// Request that owns the delivery.
    pub request: PedidoId,
    /// Merged PR.
    pub pr: NumeroPr,
    /// Merge commit oid.
    pub sha: Sha,
}

/// Pure verdict over the view: the merge oid when the PR is merged with a
/// known head and a valid oid; `None` on any doubt (fail-closed).
///
/// The `git` ancestry is confirmed by the caller ([`Watcher::tick`] does it
/// with the injected `Git`).
#[must_use]
pub fn verdict(view: &PrView, heads: &[Sha]) -> Option<Sha> {
    if view.state != PrState::Merged {
        return None;
    }
    let head = Sha::nuevo(view.head.clone()).ok()?;
    if !heads.contains(&head) {
        return None;
    }
    Sha::nuevo(view.merge_commit.clone()?).ok()
}

/// What one watcher pass did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PassOutput {
    /// PRs detected as merged in this pass.
    pub merged: Vec<Merged>,
    /// Forge queries in this pass (criterion 1).
    pub queries: usize,
}

/// Persisted watcher memory: what was reported is never queried again, even
/// after a restart, plus the backoff and the cursor.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Memory {
    #[serde(default)]
    reported: Vec<u64>,
    #[serde(default)]
    retry_at: u64,
    #[serde(default)]
    cursor: usize,
}

/// The engine job: watches registered PRs with a budget and a backoff.
#[derive(Debug)]
pub struct Watcher {
    /// `gh` queries per pass.
    budget: usize,
    /// Silent ticks after a transient failure.
    backoff: u64,
    /// PRs already reported: never queried again.
    reported: HashSet<u64>,
    /// First tick that queries again after a transient failure.
    retry_at: u64,
    /// Rotating cursor: the next pass resumes where the budget cut.
    cursor: usize,
}

impl Watcher {
    /// New watcher with its budget and backoff.
    #[must_use]
    pub fn new(budget: usize, backoff: u64) -> Self {
        Self {
            budget,
            backoff,
            reported: HashSet::new(),
            retry_at: 0,
            cursor: 0,
        }
    }

    /// Loads the memory (reported PRs, backoff, cursor); a missing or
    /// corrupt file is a new watcher, never an error.
    #[must_use]
    pub fn load(path: &Path, budget: usize, backoff: u64) -> Self {
        let mut watcher = Self::new(budget, backoff);
        let Ok(text) = std::fs::read_to_string(path) else {
            return watcher;
        };
        if let Ok(memory) = serde_json::from_str::<Memory>(&text) {
            watcher.reported = memory.reported.into_iter().collect();
            watcher.retry_at = memory.retry_at;
            watcher.cursor = memory.cursor;
        }
        watcher
    }

    /// Saves the memory atomically (temp file plus rename).
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let mut reported: Vec<u64> = self.reported.iter().copied().collect();
        reported.sort_unstable();
        let memory = Memory {
            reported,
            retry_at: self.retry_at,
            cursor: self.cursor,
        };
        let text = serde_json::to_string(&memory).map_err(|e| e.to_string())?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, path).map_err(|e| e.to_string())
    }

    /// One pass: at most one query per PR (criterion 1). A reported PR is not
    /// queried again; a transient failure stops the pass with backoff; a hard
    /// failure or doubt is fail-closed for that PR only.
    pub fn tick<F: Forge>(
        &mut self,
        tick: u64,
        watched: &[Watched],
        forge: &mut F,
        git: &impl Git,
        base: &str,
    ) -> PassOutput {
        let mut output = PassOutput::default();
        if tick < self.retry_at || self.budget == 0 {
            return output;
        }
        let total = watched.len();
        if total == 0 {
            return output;
        }
        let mut seen: HashSet<u64> = HashSet::new();
        let mut fetched: HashMap<&Path, Option<String>> = HashMap::new();
        let mut visited = 0;
        for step in 0..total {
            if output.queries >= self.budget {
                break;
            }
            let item = &watched[(self.cursor + step) % total];
            visited += 1;
            let number = item.pr.get();
            if self.reported.contains(&number) || !seen.insert(number) {
                continue;
            }
            let view = match forge.view(item.pr) {
                Ok(view) => view,
                Err(ForgeError::Transient(_)) => {
                    output.queries += 1;
                    self.retry_at = tick.saturating_add(self.backoff).max(tick + 1);
                    break;
                }
                Err(ForgeError::Hard(_)) => {
                    output.queries += 1;
                    continue;
                }
            };
            output.queries += 1;
            let Some(merge_commit) = verdict(&view, &item.heads) else {
                continue;
            };
            if !fetched.contains_key(item.repo.as_path()) {
                let main = Self::fetch_main(git, &item.repo, base);
                fetched.insert(item.repo.as_path(), main);
            }
            let Some(main) = fetched.get(item.repo.as_path()).and_then(Option::as_ref) else {
                continue;
            };
            let args = [
                "merge-base",
                "--is-ancestor",
                view.head.as_str(),
                main.as_str(),
            ];
            if git.correr(&item.repo, &args).is_err() {
                continue;
            }
            self.reported.insert(number);
            output.merged.push(Merged {
                request: item.request.clone(),
                pr: item.pr,
                sha: merge_commit,
            });
        }
        self.cursor = (self.cursor + visited) % total;
        output
    }

    /// Lazy `fetch` for the pass plus the current main; `None` on any doubt
    /// (a failed `fetch` leaves the whole pass without reports).
    fn fetch_main(git: &impl Git, repo: &Path, base: &str) -> Option<String> {
        git.correr(repo, &["fetch", "origin", base]).ok()?;
        let reference = format!("refs/remotes/origin/{base}");
        let main = git.correr(repo, &["rev-parse", reference.as_str()]).ok()?;
        let first = main.lines().next().unwrap_or("").trim();
        if first.is_empty() {
            return None;
        }
        Some(first.to_string())
    }
}

fn is_transient(detail: &str) -> bool {
    detail.to_lowercase().contains("rate limit")
}

/// Production forge: `gh api repos/{name}/pulls/{n}`.
struct GhForge {
    repo: String,
    name: String,
}

impl Forge for GhForge {
    fn view(&mut self, pr: NumeroPr) -> Result<PrView, ForgeError> {
        let route = format!("repos/{}/pulls/{}", self.name, pr.get());
        let raw = GhCli.api(&self.repo, &route).map_err(|d| {
            if is_transient(&d) {
                ForgeError::Transient(d)
            } else {
                ForgeError::Hard(d)
            }
        })?;
        let value: Value =
            serde_json::from_str(&raw).map_err(|_| ForgeError::Hard("invalid PR answer".into()))?;
        PrView::from_rest(&value).ok_or_else(|| ForgeError::Hard("invalid PR answer".into()))
    }
}

/// Bridge op `pr.watch_merged`.
///
/// Payload: `{"repo": DIR, "base": "main", "tick": N, "state": PATH,
/// "watched": [{"request": ID, "pr": N, "heads": [SHA, ...]}]}`.
/// Answer: `{"merged": [{"request": ID, "pr": N, "sha": SHA}], "queries": N}`.
pub fn op_watch_merged(payload: &Value) -> Result<Value, String> {
    let repo = payload
        .get("repo")
        .and_then(Value::as_str)
        .ok_or("pr.watch_merged: payload needs {\"repo\": DIR}")?;
    let base = payload
        .get("base")
        .and_then(Value::as_str)
        .unwrap_or("main");
    let tick = payload.get("tick").and_then(Value::as_u64).unwrap_or(0);
    let state_path = payload
        .get("state")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let list = payload
        .get("watched")
        .and_then(Value::as_array)
        .ok_or("pr.watch_merged: payload needs {\"watched\": [...]}")?;
    if list.is_empty() {
        return Ok(json!({"merged": [], "queries": 0}));
    }
    let name = GhCli.repo_visto(repo).map_err(|d| {
        let prefix = if is_transient(&d) { "transient: " } else { "" };
        format!("{prefix}gh config --get remote.origin.url: {d}")
    })?;
    let mut watched = Vec::new();
    for item in list {
        let request = item
            .get("request")
            .and_then(Value::as_str)
            .ok_or("pr.watch_merged: watched item without {\"request\"}")?;
        let pr = item
            .get("pr")
            .and_then(Value::as_u64)
            .ok_or("pr.watch_merged: watched item without {\"pr\"}")?;
        let heads: Vec<Sha> = item
            .get("heads")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .filter_map(|s| Sha::nuevo(s.to_string()).ok())
                    .collect()
            })
            .unwrap_or_default();
        watched.push(Watched {
            request: PedidoId::nuevo(request.to_string()).map_err(|e| e.to_string())?,
            pr: NumeroPr::nuevo(pr).map_err(|e| e.to_string())?,
            heads,
            repo: PathBuf::from(repo),
        });
    }
    let mut watcher = match &state_path {
        Some(path) => Watcher::load(path, QUERY_BUDGET, TRANSIENT_BACKOFF),
        None => Watcher::new(QUERY_BUDGET, TRANSIENT_BACKOFF),
    };
    let mut forge = GhForge {
        repo: repo.to_string(),
        name,
    };
    let output = watcher.tick(tick, &watched, &mut forge, &GitCli, base);
    if let Some(path) = &state_path {
        watcher.save(path)?;
    }
    let merged: Vec<Value> = output
        .merged
        .iter()
        .map(|m| json!({"request": m.request.to_string(), "pr": m.pr.get(), "sha": m.sha.as_str()}))
        .collect();
    Ok(json!({"merged": merged, "queries": output.queries}))
}
