//! `relay recursos barrer <inbox>` through the real binary: the dry run
//! only reports, the real run frees a closed request's worktree.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::testkit::repo::Repo;
use serde_json::{json, Value};
use std::path::Path;

const ID: &str = "TK-1--PM-a--001";

fn sweep(repo: &Repo, inbox: &Path, extra: &[&str]) -> Vec<Value> {
    let out = relay_core::testkit::bin::relay!()
        .current_dir(repo.app())
        .args(["recursos", "barrer"])
        .arg(inbox)
        .arg("--json")
        .args(extra)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn the_sweep_frees_a_closed_worktree_and_its_dry_run_does_not() {
    let repo = Repo::new().unwrap();
    let gestion = repo.base().join("gestion");
    let inbox = gestion.join("inbox");
    std::fs::create_dir_all(inbox.join(".lanzar")).unwrap();
    let dir = relay_core::fs::worktrees_root(repo.app()).join(ID);
    let dir_s = dir.to_string_lossy().into_owned();
    let branch = format!("dev/{ID}");
    repo.git(&["worktree", "add", "-q", "-b", &branch, &dir_s, "main"])
        .unwrap();
    let entry = json!({"id": ID, "project": repo.app(), "branch": branch,
        "base": repo.head(), "gestion": gestion, "directory": dir_s,
        "ticket": "TK-1", "pm": "PM-a"});
    std::fs::write(
        repo.app()
            .join(".git/worktrees")
            .join(ID)
            .join("relay-dev.json"),
        entry.to_string(),
    )
    .unwrap();
    std::fs::write(inbox.join(".lanzar/log"), format!("{entry}\n")).unwrap();
    let mut receipt = entry;
    receipt["status"] = json!("closed");
    receipt["commit"] = json!(repo.head());
    std::fs::write(
        inbox.join(".lanzar").join(format!("{ID}.delivery")),
        receipt.to_string(),
    )
    .unwrap();

    let rows = sweep(&repo, &inbox, &["--dry-run"]);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["request"], ID);
    assert_eq!(rows[0]["state"], "closed");
    assert_eq!(rows[0]["action"], "would-free-all");
    assert!(dir.exists(), "a dry run frees nothing");

    let rows = sweep(&repo, &inbox, &[]);
    assert_eq!(rows[0]["action"], "free-all", "{rows:?}");
    assert!(!dir.exists());
    assert!(sweep(&repo, &inbox, &[]).is_empty());
}
