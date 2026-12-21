//! Merged-PR watcher (RUST-63): with the forge double, 100 open PRs cost at
//! most one query per PR and per pass; a merged PR with a known head reports
//! its oid exactly once, with backoff on an exhausted quota and fail-closed on
//! any doubt.
//!
//! Parity with the Python it replaces (`ya_mergeada`) is checked
//! against `fixtures/merged_watch/expected.json`, captured from that Python
//! before the bridge.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_core::ids::{NumeroPr, PedidoId, Sha};
use relay_engine_base::merged_watch::{
    verdict, Forge, ForgeError, Merged, PrState, PrView, Watched, Watcher,
};
use relay_git::arbol::FalsoGit;
use std::collections::HashMap;
use std::path::PathBuf;

const MANIFEST: &str = env!("CARGO_MANIFEST_DIR");
const HEAD: &str = "b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2";
const MERGE: &str = "e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5";
// The watcher's production defaults; tests own the values they exercise.
const QUERY_BUDGET: usize = 100;
const TRANSIENT_BACKOFF: u64 = 5;

fn sha(text: &str) -> Sha {
    Sha::nuevo(text.to_string()).expect("test sha")
}

fn request(n: u64) -> PedidoId {
    PedidoId::nuevo(format!("REQ-{n}")).expect("test request")
}

fn number(n: u64) -> NumeroPr {
    NumeroPr::nuevo(n).expect("test pr")
}

fn watched(n: u64, heads: Vec<Sha>) -> Watched {
    Watched {
        request: request(n),
        pr: number(n),
        heads,
        repo: PathBuf::from(format!("/repo{n}")),
    }
}

fn open() -> PrView {
    PrView {
        state: PrState::Open,
        head: HEAD.to_string(),
        merge_commit: None,
    }
}

fn merged() -> PrView {
    PrView {
        state: PrState::Merged,
        head: HEAD.to_string(),
        merge_commit: Some(MERGE.to_string()),
    }
}

/// Forge double: scripted views, counts every call (criterion 1).
#[derive(Default)]
struct FakeForge {
    views: HashMap<u64, Result<PrView, ForgeError>>,
    calls: Vec<u64>,
}

impl FakeForge {
    fn with(mut self, pr: u64, view: Result<PrView, ForgeError>) -> Self {
        self.views.insert(pr, view);
        self
    }
}

impl Forge for FakeForge {
    fn view(&mut self, pr: NumeroPr) -> Result<PrView, ForgeError> {
        self.calls.push(pr.get());
        self.views
            .remove(&pr.get())
            .unwrap_or(Err(ForgeError::Hard("no view".to_string())))
    }
}

fn git_ok() -> FalsoGit {
    FalsoGit::default()
        .con("fetch origin main", Ok(""))
        .con("rev-parse refs/remotes/origin/main", Ok("mainsha"))
        .con(&format!("merge-base --is-ancestor {HEAD} mainsha"), Ok(""))
}

#[test]
fn a_hundred_open_prs_cost_one_query_each() {
    let list: Vec<Watched> = (1..=100).map(|n| watched(n, vec![sha(HEAD)])).collect();
    let mut forge = FakeForge::default();
    for n in 1..=100 {
        forge = forge.with(n, Ok(open()));
    }
    let git = git_ok();
    let mut watcher = Watcher::new(QUERY_BUDGET, TRANSIENT_BACKOFF);
    let output = watcher.tick(1, &list, &mut forge, &git, "main");
    assert!(output.merged.is_empty());
    assert_eq!(output.queries, 100);
    assert_eq!(forge.calls.len(), 100);
    // The next pass costs one per PR again: no more, and no false memory.
    for n in 1..=100 {
        forge = forge.with(n, Ok(open()));
    }
    let output = watcher.tick(2, &list, &mut forge, &git, "main");
    assert_eq!(output.queries, 100);
    assert_eq!(forge.calls.len(), 200);
}

#[test]
fn merged_with_known_head_reports_the_merge_sha() {
    let list = vec![watched(7, vec![sha(HEAD)])];
    let mut forge = FakeForge::default().with(7, Ok(merged()));
    let git = git_ok();
    let mut watcher = Watcher::new(QUERY_BUDGET, TRANSIENT_BACKOFF);
    let output = watcher.tick(1, &list, &mut forge, &git, "main");
    assert_eq!(
        output.merged,
        vec![Merged {
            request: request(7),
            pr: number(7),
            sha: sha(MERGE),
        }]
    );
    assert_eq!(output.queries, 1);
}

#[test]
fn a_reported_pr_is_not_queried_again_even_after_restart() {
    let dir = tempfile::tempdir().expect("tempdir");
    let state = dir.path().join("watcher.json");
    let list = vec![watched(7, vec![sha(HEAD)])];
    let git = git_ok();
    let mut watcher = Watcher::new(QUERY_BUDGET, TRANSIENT_BACKOFF);
    let mut forge = FakeForge::default().with(7, Ok(merged()));
    let output = watcher.tick(1, &list, &mut forge, &git, "main");
    assert_eq!(output.merged.len(), 1);
    watcher.save(&state).expect("save");
    // Second pass: the reported PR is not queried although still watched.
    let output = watcher.tick(2, &list, &mut forge, &git, "main");
    assert!(output.merged.is_empty());
    assert_eq!(output.queries, 0);
    assert_eq!(forge.calls, vec![7]);
    // After a restart (loaded from disk) it is not queried either.
    let mut reloaded = Watcher::load(&state, QUERY_BUDGET, TRANSIENT_BACKOFF);
    let mut forge = FakeForge::default().with(7, Ok(merged()));
    let output = reloaded.tick(3, &list, &mut forge, &git, "main");
    assert!(output.merged.is_empty());
    assert_eq!(output.queries, 0);
    assert!(forge.calls.is_empty());
}

#[test]
fn a_transient_error_stops_the_pass_with_backoff() {
    let list: Vec<Watched> = (1..=5).map(|n| watched(n, vec![sha(HEAD)])).collect();
    let mut forge = FakeForge::default();
    for n in [1, 2, 4, 5] {
        forge = forge.with(n, Ok(open()));
    }
    forge = forge.with(3, Err(ForgeError::Transient("quota exhausted".to_string())));
    let git = git_ok();
    let mut watcher = Watcher::new(QUERY_BUDGET, TRANSIENT_BACKOFF);
    let output = watcher.tick(1, &list, &mut forge, &git, "main");
    assert!(output.merged.is_empty());
    assert_eq!(forge.calls, vec![1, 2, 3]);
    // Inside the backoff: zero queries.
    let output = watcher.tick(2, &list, &mut forge, &git, "main");
    assert_eq!(output.queries, 0);
    assert_eq!(forge.calls, vec![1, 2, 3]);
    // After the backoff it resumes where it stopped (rotating cursor, 3 not skipped).
    for n in [1, 2, 4, 5] {
        forge = forge.with(n, Ok(open()));
    }
    forge = forge.with(3, Ok(open()));
    let output = watcher.tick(1 + TRANSIENT_BACKOFF, &list, &mut forge, &git, "main");
    assert_eq!(output.queries, 5);
    assert!(forge.calls.contains(&3));
}

#[test]
fn hard_errors_and_doubt_are_fail_closed_for_that_pr_only() {
    let other = "f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6";
    let list: Vec<Watched> = vec![
        watched(1, vec![sha(HEAD)]),
        watched(2, vec![sha(HEAD)]),
        watched(3, vec![sha(HEAD)]),
        watched(4, vec![sha(HEAD)]),
        watched(5, vec![sha(HEAD)]),
        watched(6, vec![sha(HEAD)]),
        watched(7, vec![]),
    ];
    let view = |state, head: &str, merge_commit: Option<&str>| PrView {
        state,
        head: head.to_string(),
        merge_commit: merge_commit.map(str::to_string),
    };
    let mut forge = FakeForge::default()
        .with(1, Err(ForgeError::Hard("broken json".to_string())))
        .with(2, Ok(open()))
        .with(3, Ok(view(PrState::Closed, HEAD, None)))
        .with(4, Ok(view(PrState::Merged, other, Some(MERGE))))
        .with(5, Ok(view(PrState::Merged, HEAD, None)))
        .with(6, Ok(merged()))
        .with(7, Ok(merged()));
    // The ancestry check fails: PR 6 does not report either, and the pass survives.
    let git = FalsoGit::default()
        .con("fetch origin main", Ok(""))
        .con("rev-parse refs/remotes/origin/main", Ok("mainsha"))
        .con(
            &format!("merge-base --is-ancestor {HEAD} mainsha"),
            Err("not an ancestor"),
        );
    let mut watcher = Watcher::new(QUERY_BUDGET, TRANSIENT_BACKOFF);
    let output = watcher.tick(1, &list, &mut forge, &git, "main");
    assert!(output.merged.is_empty());
    // Every PR is queried, PR 7 too (no known heads): doubt decides, not the call.
    assert_eq!(output.queries, 7);
}

#[test]
fn the_budget_cuts_the_pass_and_the_cursor_resumes() {
    let list: Vec<Watched> = (1..=25).map(|n| watched(n, vec![sha(HEAD)])).collect();
    let mut forge = FakeForge::default();
    for n in 1..=25 {
        forge = forge.with(n, Ok(open()));
    }
    let git = git_ok();
    let mut watcher = Watcher::new(10, TRANSIENT_BACKOFF);
    let output = watcher.tick(1, &list, &mut forge, &git, "main");
    assert_eq!(output.queries, 10);
    assert_eq!(forge.calls, (1..=10).collect::<Vec<_>>());
    for n in 1..=25 {
        forge = forge.with(n, Ok(open()));
    }
    let output = watcher.tick(2, &list, &mut forge, &git, "main");
    assert_eq!(forge.calls[10..], (11..=20).collect::<Vec<_>>());
    assert_eq!(output.queries, 10);
    for n in 1..=25 {
        forge = forge.with(n, Ok(open()));
    }
    let output = watcher.tick(3, &list, &mut forge, &git, "main");
    assert_eq!(output.queries, 10);
    assert_eq!(forge.calls[20..], vec![21, 22, 23, 24, 25, 1, 2, 3, 4, 5]);
}

fn fixture(name: &str) -> serde_json::Value {
    let path = format!("{MANIFEST}/tests/fixtures/merged_watch/{name}");
    serde_json::from_str(&std::fs::read_to_string(path).expect("fixture")).expect("json")
}

#[test]
fn verdict_matches_the_python_it_replaces() {
    let views = fixture("views.json");
    let expected = fixture("expected.json");
    let views = views.get("views").expect("views");
    let verdicts = expected.get("verdicts").expect("verdicts");
    let known = vec![sha(views["merged"]["headRefOid"].as_str().expect("head"))];

    // Same verdict as `ya_mergeada` without the `git` step (the caller
    // confirms it): MERGED + known head + oid gives the oid, anything else
    // gives None. `doubtful` and `no_oid` reach None too: doubt is parity.
    let cases = [
        ("merged_known_ancestor", "merged"),
        ("open", "open"),
        ("closed", "closed"),
        ("doubtful", "doubtful"),
        ("no_oid", "merged_no_oid"),
    ];
    // The `gh pr view --json` shape of the fixture, read here: product parses
    // REST ([`PrView::from_rest`]); this parity test only needs the verdict.
    let desde_gh = |v: &serde_json::Value| -> Option<PrView> {
        Some(PrView {
            state: PrState::parse(v.get("state")?.as_str()?)?,
            head: v.get("headRefOid")?.as_str()?.to_string(),
            merge_commit: v
                .get("mergeCommit")
                .and_then(|m| m.get("oid"))
                .and_then(serde_json::Value::as_str)
                .map(str::to_string),
        })
    };
    for (name, view) in cases {
        let oid = views
            .get(view)
            .and_then(desde_gh)
            .and_then(|v| verdict(&v, &known))
            .map(|s| s.as_str().to_string());
        let wanted = verdicts[name].as_str().map(str::to_string);
        assert_eq!(oid, wanted, "parity {name}");
    }
    // Foreign or missing head: None on both sides.
    let foreign = desde_gh(&views["merged_foreign"]).expect("view");
    assert_eq!(verdict(&foreign, &known), None);
    let view = desde_gh(&views["merged"]).expect("view");
    assert_eq!(verdict(&view, &[]), None);
    // Ancestry is the caller's: without it Python says None and the pure
    // verdict says the oid; `tick` with a broken `git` does not report.
    assert!(verdict(&view, &known).is_some());
    assert_eq!(
        verdicts["merged_known_no_ancestor"],
        serde_json::Value::Null
    );
    let mut forge = FakeForge::default().with(9, Ok(merged()));
    let broken_git = FalsoGit::default();
    let mut watcher = Watcher::new(QUERY_BUDGET, TRANSIENT_BACKOFF);
    let output = watcher.tick(1, &[watched(9, known)], &mut forge, &broken_git, "main");
    assert!(output.merged.is_empty());
}

#[test]
fn each_repo_fetches_its_own_main() {
    use std::path::Path;
    /// Git that answers per repo: the main of A only contains head A.
    struct PerRepo;
    impl relay_git::Git for PerRepo {
        fn correr(&self, repo: &Path, args: &[&str]) -> Result<String, relay_git::Error> {
            let repo = repo.to_string_lossy().into_owned();
            let main = format!("main-of-{repo}");
            let key = args.join(" ");
            if key == "fetch origin main" {
                return Ok(String::new());
            }
            if key == "rev-parse refs/remotes/origin/main" {
                return Ok(main);
            }
            if args.len() == 4
                && args[0] == "merge-base"
                && args[1] == "--is-ancestor"
                && args[2].contains(repo.as_str())
                && args[3] == main.as_str()
            {
                return Ok(String::new());
            }
            Err(relay_git::Error::Git {
                args: key,
                detalle: "not an ancestor".to_string(),
            })
        }
    }
    // Heads name their repo so the double can tell a crossed check.
    let head_a = format!("{}a", "a0".repeat(20));
    let head_b = format!("{}b", "b0".repeat(20));
    let merge_a = "a1".repeat(20);
    let merge_b = "b1".repeat(20);
    let list = vec![
        Watched {
            request: request(21),
            pr: number(21),
            heads: vec![sha(&head_a)],
            repo: PathBuf::from("a"),
        },
        Watched {
            request: request(22),
            pr: number(22),
            heads: vec![sha(&head_b)],
            repo: PathBuf::from("b"),
        },
    ];
    let mut forge = FakeForge::default()
        .with(
            21,
            Ok(PrView {
                state: PrState::Merged,
                head: head_a.clone(),
                merge_commit: Some(merge_a),
            }),
        )
        .with(
            22,
            Ok(PrView {
                state: PrState::Merged,
                head: head_b.clone(),
                merge_commit: Some(merge_b),
            }),
        );
    let mut watcher = Watcher::new(QUERY_BUDGET, TRANSIENT_BACKOFF);
    let output = watcher.tick(1, &list, &mut forge, &PerRepo, "main");
    // Without a fetch per repo, the second PR would be checked against the
    // first repo's main and would not report.
    assert_eq!(output.merged.len(), 2);
}

/// Offline `git` in a fixture repo (the testkit only creates branches and
/// commits; the merge belongs to this scenario).
fn run_git(repo: &std::path::Path, args: &[&str]) -> Result<String, String> {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "fixture")
        .env("GIT_AUTHOR_EMAIL", "fixture@local")
        .env("GIT_COMMITTER_NAME", "fixture")
        .env("GIT_COMMITTER_EMAIL", "fixture@local")
        .env("GIT_AUTHOR_DATE", "2020-01-01T00:00:00+00:00")
        .env("GIT_COMMITTER_DATE", "2020-01-01T00:00:00+00:00")
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

#[test]
fn real_git_fetch_and_ancestry_without_network() {
    // Fixture repos in a tempdir: `fetch` from the local remote and
    // `merge-base` decide for real, with no `gh` and no network.
    let base = tempfile::tempdir().expect("tempdir");
    let (_bare, clone) = relay_core::testkit::git::with_remote(base.path(), "r").expect("remote");
    relay_core::testkit::git::branch(&clone, "feature").expect("branch");
    let head = relay_core::testkit::git::commit_file(&clone, "f.txt", "change\n", "feature")
        .expect("commit");
    relay_core::testkit::git::checkout(&clone, "main").expect("main");
    run_git(
        &clone,
        &["merge", "-q", "--no-ff", "feature", "-m", "merge"],
    )
    .expect("merge");
    let merge = run_git(&clone, &["rev-parse", "HEAD"]).expect("merge sha");
    run_git(&clone, &["push", "-q", "origin", "main"]).expect("push");
    let git = relay_git::GitCli;
    let mut forge = FakeForge::default().with(
        11,
        Ok(PrView {
            state: PrState::Merged,
            head: head.clone(),
            merge_commit: Some(merge.clone()),
        }),
    );
    let list = vec![Watched {
        request: request(11),
        pr: number(11),
        heads: vec![sha(&head)],
        repo: clone.clone(),
    }];
    let mut watcher = Watcher::new(QUERY_BUDGET, TRANSIENT_BACKOFF);
    let output = watcher.tick(1, &list, &mut forge, &git, "main");
    assert_eq!(
        output.merged,
        vec![Merged {
            request: request(11),
            pr: number(11),
            sha: sha(&merge),
        }]
    );
    // A head outside main does not report even if the view says MERGED.
    let outside = "d0".repeat(20);
    let mut forge = FakeForge::default().with(
        12,
        Ok(PrView {
            state: PrState::Merged,
            head: outside.clone(),
            merge_commit: Some(merge),
        }),
    );
    let list = vec![Watched {
        request: request(12),
        pr: number(12),
        heads: vec![sha(&outside)],
        repo: clone,
    }];
    let mut watcher = Watcher::new(QUERY_BUDGET, TRANSIENT_BACKOFF);
    let output = watcher.tick(1, &list, &mut forge, &git, "main");
    assert!(output.merged.is_empty());
}

// Replaces the quota cases of `scripts/tests/test_gh_cuota.py` that covered
// the Python polling: budget and backoff now live behind the binary.
#[test]
fn watch_merged_with_nothing_watched_does_not_query() {
    let mut forge = FakeForge::default();
    let git = FalsoGit::default();
    let mut watcher = Watcher::new(QUERY_BUDGET, TRANSIENT_BACKOFF);
    let output = watcher.tick(1, &[], &mut forge, &git, "main");
    assert_eq!(output.queries, 0);
    assert!(output.merged.is_empty());
}

#[test]
fn rest_view_maps_merged_and_open() {
    let merged = serde_json::json!({"state": "closed", "merged": true, "head": {"sha": HEAD}, "merge_commit_sha": MERGE});
    let view = PrView::from_rest(&merged).expect("view");
    assert_eq!(view.state, PrState::Merged);
    assert_eq!(view.head, HEAD);
    let open = serde_json::json!({"state": "open", "merged": false, "head": {"sha": HEAD}});
    let view = PrView::from_rest(&open).expect("view");
    assert_eq!(view.state, PrState::Open);
}
