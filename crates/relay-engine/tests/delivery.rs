//! RUST-60 stage 3: `delivery.validate` / `delivery.live_entry` over a real
//! git repo in a tempdir (the request checks of `entregar`).

#![allow(clippy::unwrap_used)]

use relay_engine::delivery::{live_entry, validate};
use relay_git::arbol::GitCli;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::Command;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

struct Fixture {
    _tmp: tempfile::TempDir,
    entry: serde_json::Value,
    dir: PathBuf,
    base: String,
}

const ID: &str = "EJ-1--PM-x--1";

/// A gestion with one launched request and its managed worktree.
fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let app = root.join("app");
    std::fs::create_dir_all(&app).unwrap();
    git(&app, &["init", "-q", "-b", "main"]);
    std::fs::write(app.join("a.txt"), "a\n").unwrap();
    git(&app, &["add", "a.txt"]);
    git(&app, &["commit", "-q", "-m", "base"]);
    let base = git(&app, &["rev-parse", "HEAD"]);
    let dir = root.join(".scrum-worktrees").join("app").join(ID);
    git(
        &app,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            &format!("dev/{ID}"),
            dir.to_str().unwrap(),
            &base,
        ],
    );
    let gestion = root.join("gestion");
    std::fs::create_dir_all(&gestion).unwrap();
    let datos = json!({"id": ID, "project": app, "branch": format!("dev/{ID}"), "base": base,
                       "gestion": gestion, "directory": dir});
    std::fs::write(
        app.join(".git")
            .join("worktrees")
            .join(ID)
            .join("scrum-dev.json"),
        datos.to_string(),
    )
    .unwrap();
    let mut entry = datos.clone();
    entry["ticket"] = json!("EJ-1");
    entry["pm"] = json!("PM-x");
    Fixture {
        _tmp: tmp,
        entry,
        dir,
        base,
    }
}

fn commit(f: &Fixture) -> String {
    std::fs::write(f.dir.join("b.txt"), "b\n").unwrap();
    git(&f.dir, &["add", "b.txt"]);
    git(&f.dir, &["commit", "-q", "-m", "work"]);
    git(&f.dir, &["rev-parse", "HEAD"])
}

#[test]
fn a_new_head_from_its_worktree_passes_the_request_checks() {
    let f = fixture();
    let sha = commit(&f);
    let (entry, got, errors, avisos) =
        validate(&GitCli, f.entry.clone(), &sha[..12], &f.dir, None).unwrap();
    assert_eq!(got, sha);
    assert_eq!(entry["ticket"], "EJ-1");
    assert!(
        errors.iter().all(|e| !e.contains("cambios sin commit")),
        "{errors:?}"
    );
    assert_eq!(avisos, Vec::<String>::new(), "no ticket files: no notice");
}

#[test]
fn a_dirty_tree_is_listed_with_the_other_rules() {
    let f = fixture();
    let sha = commit(&f);
    std::fs::write(f.dir.join("suelto.txt"), "x\n").unwrap();
    let (_, _, errors, _) = validate(&GitCli, f.entry.clone(), &sha, &f.dir, None).unwrap();
    assert!(
        errors.contains(
            &"el worktree tiene cambios sin commit o archivos sin seguimiento: suelto.txt"
                .to_string()
        ),
        "{errors:?}"
    );
}

#[test]
fn the_base_a_foreign_cwd_or_a_non_sha_is_refused_at_once() {
    let f = fixture();
    let new_head = "el commit entregado debe ser el HEAD nuevo del worktree";
    assert_eq!(
        validate(&GitCli, f.entry.clone(), &f.base, &f.dir, None).unwrap_err(),
        new_head
    );
    let sha = commit(&f);
    assert_eq!(
        validate(
            &GitCli,
            f.entry.clone(),
            &sha,
            f.dir.parent().unwrap(),
            None
        )
        .unwrap_err(),
        "la entrega debe ejecutarse desde el worktree del pedido"
    );
    assert_eq!(
        validate(&GitCli, f.entry.clone(), "HEAD", &f.dir, None).unwrap_err(),
        "se requiere un SHA de commit"
    );
    assert_eq!(
        validate(&GitCli, f.entry.clone(), &f.base, &f.dir, None).unwrap_err(),
        new_head
    );
}

#[test]
fn the_worktree_marker_must_match_the_launch_record() {
    let f = fixture();
    assert_eq!(live_entry(f.entry.clone()).unwrap()["id"], ID);
    let marker = f
        .dir
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("app")
        .join(".git")
        .join("worktrees")
        .join(ID)
        .join("scrum-dev.json");
    let mut datos: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&marker).unwrap()).unwrap();
    datos["base"] = json!("0000000");
    std::fs::write(&marker, datos.to_string()).unwrap();
    assert_eq!(
        live_entry(f.entry.clone()).unwrap_err(),
        "metadata no coincide con el lanzamiento"
    );
}

#[test]
fn a_launch_receipt_is_completed_the_same_commit_is_idempotent_and_another_refuses() {
    use relay_engine::delivery::prior;
    let tmp = tempfile::tempdir().unwrap();
    let lanzar = tmp.path().join(".lanzar");
    std::fs::create_dir_all(&lanzar).unwrap();
    let sha = "a".repeat(40);
    assert_eq!(prior(tmp.path(), "R-1", &sha).unwrap(), None);
    std::fs::write(
        lanzar.join("R-1.delivery"),
        r#"{"id": "R-1", "status": "lanzado"}"#,
    )
    .unwrap();
    assert_eq!(prior(tmp.path(), "R-1", &sha).unwrap(), None);
    std::fs::write(
        lanzar.join("R-1.delivery"),
        format!(r#"{{"id": "R-1", "status": "delivered", "commit": "{sha}"}}"#),
    )
    .unwrap();
    assert_eq!(
        prior(tmp.path(), "R-1", &sha).unwrap().unwrap()["commit"],
        sha
    );
    assert_eq!(
        prior(tmp.path(), "R-1", &"b".repeat(40)).unwrap_err(),
        "el pedido ya tiene otro commit entregado"
    );
}

#[test]
fn a_retry_supersedes_the_open_attempts_of_its_ticket_only() {
    use relay_engine::delivery::superseded;
    let tmp = tempfile::tempdir().unwrap();
    let lanzar = tmp.path().join(".lanzar");
    std::fs::create_dir_all(&lanzar).unwrap();
    for (id, status) in [
        ("T-1--A", "lanzado"),
        ("T-1--B", "delivered"),
        ("T-1--C", "descartado"),
        ("T-2--O", "lanzado"),
    ] {
        std::fs::write(
            lanzar.join(format!("{id}.delivery")),
            json!({"id": id, "status": status}).to_string(),
        )
        .unwrap();
    }
    let records: Vec<_> = ["T-1--A", "T-1--B", "T-1--C", "T-1--Z", "T-1--D"]
        .iter()
        .map(|id| json!({"id": id, "ticket": "T-1"}))
        .chain([json!({"id": "T-2--O", "ticket": "T-2"})])
        .collect();
    let retry = json!({"ticket": "T-1", "retry": true});
    let ids: Vec<_> = superseded(tmp.path(), &retry, "T-1--D", &records)
        .iter()
        .map(|r| r["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(ids, ["T-1--A", "T-1--B"]);
    let first = json!({"ticket": "T-1"});
    assert!(superseded(tmp.path(), &first, "T-1--D", &records).is_empty());
}
