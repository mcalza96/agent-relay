//! Git facts of `registrar-pr`: ancestry and the merge precheck.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_engine::merge_previo::previa_fusion;
use relay_git::arbol::GitCli;
use std::path::Path;

use relay_core::testkit::git::run as git;

fn commit(repo: &Path, archivo: &str, texto: &str) -> String {
    let ruta = repo.join(archivo);
    std::fs::create_dir_all(ruta.parent().unwrap()).unwrap();
    std::fs::write(ruta, texto).unwrap();
    git(repo, &["add", "."]);
    git(repo, &["commit", "-qm", archivo]);
    git(repo, &["rev-parse", "HEAD"])
}

fn repo() -> relay_core::testkit::repo::Repo {
    relay_core::testkit::repo::Repo::new().unwrap()
}

#[test]
fn ancestry_and_the_merge_precheck_name_the_conflict() {
    let d = repo();
    let p = d.app();
    let base = commit(p, "a.txt", "uno\n");
    git(p, &["checkout", "-qb", "pr"]);
    let head = commit(p, "a.txt", "pr\n");
    git(p, &["checkout", "-q", "main"]);
    assert!(relay_git::ancestro_verified(&GitCli, p, &base, &head).unwrap());
    let main = commit(p, "a.txt", "main\n");
    assert!(!relay_git::ancestro_verified(&GitCli, p, &main, &head).unwrap());
    assert!(relay_git::ancestro_verified(&GitCli, p, "0000000", &head).is_err());
    assert_eq!(
        previa_fusion(&GitCli, p, &main, &head).unwrap(),
        (false, vec!["a.txt".to_string()])
    );
    git(p, &["checkout", "-qb", "limpia", &base]);
    let limpia = commit(p, "b.txt", "otro\n");
    assert_eq!(
        previa_fusion(&GitCli, p, &main, &limpia).unwrap(),
        (true, vec![])
    );
}
