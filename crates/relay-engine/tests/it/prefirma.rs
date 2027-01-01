//! The native presign over a real repo (replaces the git half of the Python
//! `prefirma.chequear`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::testkit::repo::git::run as git;
use relay_engine::prefirma::{borrados_de_pr, chequear, prefirma_de_pr};
use relay_git::arbol::{Git, GitCli};
use relay_git::Error;
use serde_json::json;
use std::path::Path;

fn commit(repo: &Path, archivo: &str, texto: &str) -> String {
    let ruta = repo.join(archivo);
    std::fs::create_dir_all(ruta.parent().unwrap()).unwrap();
    std::fs::write(ruta, texto).unwrap();
    git(repo, &["add", "."]);
    git(repo, &["commit", "-qm", archivo]);
    git(repo, &["rev-parse", "HEAD"])
}

fn repo() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    relay_core::testkit::repo::init(d.path()).unwrap();
    d
}

const DOS: &str = "def test_a():\n    assert 1 == 1\n    assert 2 == 2\n";
const UNO: &str = "def test_a():\n    assert 1 == 1\n";

/// Real git, except that every command starting with `.0` fails.
struct Falla(&'static str);

impl Git for Falla {
    fn correr(&self, repo: &Path, args: &[&str]) -> Result<String, Error> {
        if args.join(" ").starts_with(self.0) {
            return Err(Error::Git {
                args: args.join(" "),
                detalle: "transient".to_string(),
            });
        }
        GitCli.correr(repo, args)
    }
}

/// `main` (with `origin/main` on it) holding a two-assert test, and a branch
/// `pr` checked out from it.
fn repo_con_pr() -> tempfile::TempDir {
    let d = repo();
    let p = d.path();
    let main = commit(p, "tests/test_x.py", DOS);
    git(p, &["update-ref", "refs/remotes/origin/main", &main]);
    git(p, &["checkout", "-qb", "pr"]);
    d
}

#[test]
fn sin_repo_pasa_sin_detalles() {
    let d = tempfile::tempdir().unwrap();
    let s = chequear(&GitCli, d.path(), "a", "b").unwrap();
    assert!(s.ok && s.detalles.is_empty() && s.avisos.is_empty());
}

// PREFIRMA-DIFF-NETO: an assert deleted in the first of two commits is
// reported when the second one is delivered, exactly as the merge reads it.
#[test]
fn an_assert_deleted_in_an_earlier_commit_is_reported_as_the_merge_does() {
    use relay_gate::borrados::{revisar, Salida};
    let d = repo_con_pr();
    let p = d.path();
    let main = git(p, &["rev-parse", "main"]);
    commit(p, "tests/test_x.py", UNO);
    let head = commit(p, "b.txt", "dos\n");

    let entry = json!({"project": p.to_str().unwrap(), "base": main});
    let data = json!({"pr_head": head, "commit": head});
    let s = prefirma_de_pr(&GitCli, &entry, &data).unwrap();
    let corto = &head[..12];
    assert!(
        s.avisos
            .contains(&format!("{corto} tests/test_x.py: assert 2 == 2")),
        "{:?}",
        s.avisos
    );
    let Salida::Rechazo(_, hallados) = revisar(&GitCli, p, &head, None, "tests/*").unwrap() else {
        panic!("the merge must refuse the same head");
    };
    assert_eq!(
        borrados_de_pr(&GitCli, p, &main, &head).unwrap(),
        hallados,
        "one reader"
    );
}

#[test]
fn an_assert_deleted_and_restored_is_not_reported() {
    let d = repo_con_pr();
    let p = d.path();
    let main = git(p, &["rev-parse", "main"]);
    commit(p, "tests/test_x.py", UNO);
    commit(p, "tests/test_x.py", DOS);
    let head = commit(p, "b.txt", "dos\n");
    let s = chequear(&GitCli, p, &main, &head).unwrap();
    assert!(s.ok && s.avisos.is_empty(), "{:?}", s.avisos);
    assert!(borrados_de_pr(&GitCli, p, &main, &head).unwrap().is_empty());
    // Nor one the branch itself added, dropped by the delivered commit.
    commit(p, "tests/test_x.py", &format!("{DOS}    assert 3 == 3\n"));
    let head = commit(p, "tests/test_x.py", DOS);
    let s = chequear(&GitCli, p, &main, &head).unwrap();
    assert!(s.ok && s.avisos.is_empty(), "{:?}", s.avisos);
}

// PREFIRMA-DIFF-NETO: git failing at any step, or a commit that does not
// exist, is "not verified": never a pass and never a finding.
#[test]
fn a_git_failure_is_not_verified_and_never_a_pass() {
    let d = repo_con_pr();
    let p = d.path();
    let main = git(p, &["rev-parse", "main"]);
    let head = commit(p, "tests/test_x.py", UNO);
    let falso = "0123456789abcdef0123456789abcdef01234567";
    assert!(chequear(&GitCli, p, &main, falso).is_err());
    assert!(borrados_de_pr(&GitCli, p, &main, falso).is_err());
    let entry = json!({"project": p.to_str().unwrap(), "base": main});
    assert!(prefirma_de_pr(&GitCli, &entry, &json!({"pr_head": falso})).is_err());
    for paso in ["for-each-ref", "rev-parse", "merge-base", "diff --unified"] {
        assert!(chequear(&Falla(paso), p, &main, &head).is_err(), "{paso}");
        assert!(
            borrados_de_pr(&Falla(paso), p, &main, &head).is_err(),
            "{paso}"
        );
    }
    assert!(chequear(&Falla("merge-tree"), p, &main, &head).is_err());
    // Without `origin/main` nor a recorded base there is nothing to compare.
    git(p, &["update-ref", "-d", "refs/remotes/origin/main"]);
    assert!(borrados_de_pr(&GitCli, p, "", &head).is_err());
    assert!(chequear(&GitCli, p, falso, &head).is_err());
    assert_eq!(borrados_de_pr(&GitCli, p, &main, &head).unwrap().len(), 1);
}

#[test]
fn un_conflicto_con_main_devuelve() {
    let d = repo();
    let p = d.path();
    commit(p, "a.txt", "uno\n");
    git(p, &["checkout", "-qb", "pr"]);
    let head = commit(p, "a.txt", "pr\n");
    git(p, &["checkout", "-q", "main"]);
    let main = commit(p, "a.txt", "main\n");
    let s = chequear(&GitCli, p, &main, &head).unwrap();
    assert!(!s.ok);
    assert!(
        s.devoluciones.iter().any(|d| d.contains("a.txt")),
        "{:?}",
        s.devoluciones
    );
}

/// The launch base is an ancestor of the delivery, so only today's main can
/// show a clash: main moved on the same file after the order was launched.
#[test]
fn a_clash_with_the_main_of_today_is_seen_from_the_launch_base() {
    let d = repo();
    let p = d.path();
    let base = commit(p, "a.txt", "one\n");
    git(p, &["checkout", "-qb", "pr"]);
    let head = commit(p, "a.txt", "pr\n");
    git(p, &["update-ref", "refs/remotes/origin/main", &base]);
    assert!(chequear(&GitCli, p, &base, &head).unwrap().ok);
    git(p, &["checkout", "-q", "main"]);
    let main = commit(p, "a.txt", "main\n");
    git(p, &["update-ref", "refs/remotes/origin/main", &main]);
    let s = chequear(&GitCli, p, &base, &head).unwrap();
    assert_eq!(s.devoluciones, ["merge-tree: conflicto en a.txt"]);
}

#[test]
fn prefirma_de_pr_sin_proyecto_o_head_pasa_vacia() {
    assert!(
        prefirma_de_pr(&GitCli, &json!({}), &json!({"pr_head": "x"}))
            .unwrap()
            .detalles
            .is_empty()
    );
    let d = repo();
    let p = d.path().to_str().unwrap();
    let base = commit(d.path(), "a.txt", "x\n");
    let s = prefirma_de_pr(&GitCli, &json!({"project": p, "base": base}), &json!({})).unwrap();
    assert!(s.ok && s.detalles.is_empty());
    let head = commit(d.path(), "b.txt", "y\n");
    let s = prefirma_de_pr(
        &GitCli,
        &json!({"project": p, "base": base}),
        &json!({"pr_head": head}),
    )
    .unwrap();
    assert!(s.ok, "{:?}", s.devoluciones);
}
