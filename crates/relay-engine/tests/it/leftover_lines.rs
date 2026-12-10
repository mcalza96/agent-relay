//! RUST-53A1: leftover lines over real git repos in a tempdir.
//!
//! Replace `scripts/tests/unit/sweep/test_lineas_vivas.py`: orphan
//! branches, quiet active lines, live requests, half-written records and
//! the sleep-discounted quiet time. No network: the remote is a local bare.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use relay_engine::leftover_lines::{leftovers, line_has_live_request, op_leftover_lines, Pass};
use relay_engine::proyeccion::CliDiffs;

const DAY: f64 = 86400.0;
const OLD: &str = "2020-01-01T00:00:00+00:00";

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_AUTHOR_DATE", OLD)
        .env("GIT_COMMITTER_DATE", OLD)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .output()
        .map_err(|e| format!("git runs: {e}"));
    match out {
        Ok(o) => String::from_utf8_lossy(&o.stdout).trim().to_string(),
        Err(e) => e,
    }
}

struct Fixture {
    _tmp: tempfile::TempDir,
    repo: PathBuf,
    root: PathBuf,
}

/// A repo with `main` published to a local bare, and an empty mailbox.
fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
    let base = tmp
        .path()
        .canonicalize()
        .unwrap_or_else(|_| tmp.path().to_path_buf());
    let repo = base.join("repo");
    let bare = base.join("origin.git");
    let root = base.join("inbox");
    for dir in [&repo, &root.join(".lineas"), &root.join(".lanzar")] {
        std::fs::create_dir_all(dir).unwrap_or_else(|e| panic!("mkdir: {e}"));
    }
    git(&base, &["init", "-q", "--bare", &bare.to_string_lossy()]);
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "base"]);
    git(&repo, &["remote", "add", "origin", &bare.to_string_lossy()]);
    git(&repo, &["push", "-q", "origin", "main"]);
    git(&repo, &["fetch", "-q", "origin"]);
    Fixture {
        _tmp: tmp,
        repo,
        root,
    }
}

impl Fixture {
    fn line(&self, name: &str, branch: &str, directory: &str) {
        let record = serde_json::json!({
            "linea": name, "project": self.repo.to_string_lossy(),
            "branch": branch, "directory": directory, "pm": "PM-x",
        });
        std::fs::write(
            self.root.join(".lineas").join(format!("{name}.json")),
            record.to_string(),
        )
        .unwrap_or_else(|e| panic!("write line: {e}"));
    }

    fn run(
        &self,
        running: &BTreeSet<String>,
        now: f64,
        sleep: &Vec<(f64, f64)>,
    ) -> Vec<(String, String)> {
        let repo = self.repo.to_string_lossy();
        let pass = Pass {
            root: &self.root,
            repo: &repo,
            running,
            dev_worktree: "/skill/dev_worktree.py",
            now,
            sleep,
        };
        leftovers(&pass, &relay_git::GitCli, &CliDiffs)
            .into_iter()
            .map(|l| (l.key, l.text))
            .collect()
    }

    /// An active line on `pm/<name>` whose only commit is a sync with main.
    fn quiet_line(&self, name: &str) {
        let branch = format!("pm/{name}");
        git(&self.repo, &["branch", &branch, "main"]);
        git(&self.repo, &["checkout", "-q", &branch]);
        git(
            &self.repo,
            &[
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "Sincroniza con main abc",
            ],
        );
        git(&self.repo, &["checkout", "-q", "main"]);
        self.line(name, &branch, &self.repo.join("missing").to_string_lossy());
    }
}

fn now_after_record(days: f64) -> f64 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    now + days * DAY
}

#[test]
fn an_orphan_branch_is_reported_with_a_stable_key() {
    let f = fixture();
    git(&f.repo, &["branch", "pm/x", "main"]);
    let found = f.run(&BTreeSet::new(), now_after_record(0.0), &Vec::new());
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "rama:pm/x");
    assert!(
        found[0].1.contains("sin registro de linea"),
        "{}",
        found[0].1
    );
    assert!(found[0].1.contains("branch -D pm/x"), "{}", found[0].1);
}

#[test]
fn a_quiet_line_without_own_commits_is_reported_after_three_awake_days() {
    let f = fixture();
    f.quiet_line("quiet");
    let fresh = f.run(&BTreeSet::new(), now_after_record(1.0), &Vec::new());
    assert!(fresh.iter().all(|(k, _)| k != "linea:quiet"), "{fresh:?}");
    let old = f.run(&BTreeSet::new(), now_after_record(5.0), &Vec::new());
    let mine: Vec<_> = old.iter().filter(|(k, _)| k == "linea:quiet").collect();
    assert_eq!(mine.len(), 1, "{old:?}");
    assert!(
        mine[0]
            .1
            .contains("sin commits propios sobre main desde hace 5 dias"),
        "{}",
        mine[0].1
    );
    assert!(
        mine[0]
            .1
            .contains("python3 /skill/dev_worktree.py linea descartar"),
        "{}",
        mine[0].1
    );
}

#[test]
fn sleep_is_discounted_from_the_quiet_time() {
    let f = fixture();
    f.quiet_line("slept");
    let now = now_after_record(5.0);
    let sleep = vec![(now - 4.0 * DAY, now)];
    let found = f.run(&BTreeSet::new(), now, &sleep);
    assert!(found.iter().all(|(k, _)| k != "linea:slept"), "{found:?}");
}

#[test]
fn a_live_receipt_or_a_running_dev_keeps_the_line() {
    let f = fixture();
    f.quiet_line("busy");
    let receipt = serde_json::json!({"id": "B--PM-x--1", "status": "lanzado", "linea": "busy"});
    let path = f.root.join(".lanzar").join("B--PM-x--1.delivery");
    std::fs::write(&path, receipt.to_string()).unwrap_or_else(|e| panic!("write: {e}"));
    assert!(line_has_live_request(&f.root, "busy", &BTreeSet::new()));
    let later = f.run(&BTreeSet::new(), now_after_record(5.0), &Vec::new());
    assert!(later.iter().all(|(k, _)| k != "linea:busy"), "{later:?}");

    std::fs::remove_file(&path).unwrap_or_else(|e| panic!("rm: {e}"));
    let log = serde_json::json!({"id": "B--PM-x--2", "linea": "busy", "ticket": "B"});
    std::fs::write(f.root.join(".lanzar").join("log"), format!("{log}\n"))
        .unwrap_or_else(|e| panic!("write log: {e}"));
    let running: BTreeSet<String> = ["B".to_string()].into();
    assert!(line_has_live_request(&f.root, "busy", &running));
    assert!(!line_has_live_request(&f.root, "busy", &BTreeSet::new()));
}

#[test]
fn a_record_without_branch_or_worktree_is_half_written() {
    let f = fixture();
    f.line("half", "", &f.repo.join("gone").to_string_lossy());
    let found = f.run(&BTreeSet::new(), now_after_record(0.0), &Vec::new());
    let mine: Vec<_> = found.iter().filter(|(k, _)| k == "linea:half").collect();
    assert_eq!(mine.len(), 1, "{found:?}");
    assert!(mine[0].1.contains("sin rama ni worktree"), "{}", mine[0].1);
    let keep = f.root.join("kept");
    std::fs::create_dir_all(&keep).unwrap_or_else(|e| panic!("mkdir: {e}"));
    f.line("half", "", &keep.to_string_lossy());
    let none = f.run(&BTreeSet::new(), now_after_record(0.0), &Vec::new());
    assert!(none.iter().all(|(k, _)| k != "linea:half"), "{none:?}");
}

#[test]
fn the_op_answers_text_and_key_and_rejects_a_bad_payload() {
    let f = fixture();
    git(&f.repo, &["branch", "pm/y", "main"]);
    let payload = serde_json::json!({
        "root": f.root.to_string_lossy(), "repo": f.repo.to_string_lossy(),
        "running_tickets": [], "dev_worktree": "dw", "now": now_after_record(0.0), "sleep": [],
    });
    let answer = op_leftover_lines(&payload).unwrap_or_else(|e| panic!("op: {e}"));
    assert_eq!(answer["leftovers"][0]["key"], "rama:pm/y");
    assert!(op_leftover_lines(&serde_json::json!({"repo": "x"})).is_err());
}
