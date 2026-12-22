//! `GIT_CEILING_DIRECTORIES` (TESTS-GIT-CON-TECHO): the nextest setup
//! (`relay-test-setup`) ceilings git at the test scratch dirs, so a
//! scratch folder without `.git` never inherits the developer's real
//! checkout — and a testkit repo created in that same scratch still
//! answers as its own repo.
#![allow(clippy::expect_used)]

use std::path::{Path, PathBuf};

fn canonical(path: &Path) -> PathBuf {
    relay_core::fs::canonical(path).unwrap_or_else(|e| panic!("canonical {}: {e}", path.display()))
}

/// `git -C <dir> rev-parse --git-common-dir` with the environment this
/// test process inherited (the nextest setup env): `(success, stdout)`.
fn git_common_dir(dir: &Path) -> (bool, String) {
    let output = relay_core::entorno::entorno_git()
        .arg("-C")
        .arg(dir)
        .args(["rev-parse", "--git-common-dir"])
        .output()
        .expect("run git");
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    (output.status.success(), format!("{stdout}{stderr}"))
}

#[test]
fn scratch_dir_without_git_fails_and_testkit_repo_answers_its_own() {
    // The ceiling comes from the nextest setup script: without it
    // (`cargo test` direct) there is nothing to prove, so fail loud
    // instead of passing against whatever repo sits above the scratch.
    let inherited = std::env::var_os("GIT_CEILING_DIRECTORIES")
        .filter(|v| !v.is_empty())
        .expect(
            "GIT_CEILING_DIRECTORIES is not set: run under nextest so the \
             relay-test-setup script supplies it",
        );
    let ceilings: Vec<PathBuf> = std::env::split_paths(&inherited).collect();

    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|crates| crates.parent())
        .expect("workspace root above crates/relay-core")
        .to_path_buf();
    for rel in ["target/relay-tmp", "target/tmp"] {
        let dir = root.join(rel);
        std::fs::create_dir_all(&dir).expect("create scratch dir");
        let dir = canonical(&dir);
        assert!(
            ceilings.iter().any(|c| relay_core::fs::misma_ruta(c, &dir)),
            "GIT_CEILING_DIRECTORIES ({inherited:?}) does not name {}",
            dir.display()
        );
    }

    // A plain folder inside the scratch, with no `.git` of its own:
    // git must stop at the ceiling instead of reaching the real repo.
    let scratch = canonical(&root.join("target/relay-tmp"));
    let tmp = tempfile::tempdir_in(&scratch).expect("scratch folder");
    let (ok, out) = git_common_dir(tmp.path());
    assert!(!ok, "git in a plain scratch folder reached a repo: {out}");

    // A testkit repo created in that same scratch answers as its own:
    // the ceiling only blocks the way up, never the repo at hand.
    let repo = tmp.path().join("repo");
    relay_core::testkit::repo::git::init(&repo, "marco.txt", "hola\n").expect("testkit repo");
    let (ok, out) = git_common_dir(&repo);
    assert!(ok, "git in its own testkit repo failed: {out}");
    let reported = Path::new(out.trim());
    let resolved = if reported.is_absolute() {
        reported.to_path_buf()
    } else {
        repo.join(reported)
    };
    assert!(
        relay_core::fs::misma_ruta(&resolved, &repo.join(".git")),
        "git answered {out}, not the testkit repo at {}",
        repo.display()
    );
}
