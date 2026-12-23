//! The commit a release package describes (`build::prepara`): its version,
//! the refusal of a dirty tree and the live checkout markers.

#![allow(clippy::expect_used)]

use relay_dist::build;
use relay_git::arbol::FalsoGit;
use std::path::Path;

fn double(
    status: Result<&str, &str>,
    corto: Result<&str, &str>,
    largo: Result<&str, &str>,
) -> FalsoGit {
    FalsoGit::default()
        .con("status --porcelain --untracked-files=no", status)
        .con("rev-parse --short HEAD", corto)
        .con("rev-parse HEAD", largo)
}

fn repo() -> tempfile::TempDir {
    tempfile::tempdir().expect("tempdir")
}

fn armar(dir: &Path) {
    let _ = relay_core::testkit::git::init(dir, "Cargo.toml", "[workspace]\n").expect("repo");
}

#[test]
fn prepara_lee_la_version_del_commit() {
    let tmp = repo();
    armar(tmp.path());
    let git = relay_git::GitCli;
    let version = build::prepara(&git, tmp.path()).expect("prepara");
    assert_eq!(version.larga.len(), 40);
    assert!(version.larga.starts_with(&version.corta));
}

#[test]
fn prepara_rechaza_sin_checkout() {
    let tmp = repo();
    let git = relay_git::GitCli;
    let err = build::prepara(&git, tmp.path()).expect_err("sin checkout");
    assert!(err.to_string().contains("no es el checkout"), "{err}");
}

#[test]
fn prepara_rechaza_arbol_sucio() {
    let tmp = repo();
    armar(tmp.path());
    std::fs::write(tmp.path().join("Cargo.toml"), "sucio\n").expect("ensucia");
    let git = relay_git::GitCli;
    let err = build::prepara(&git, tmp.path()).expect_err("sucio");
    assert!(err.to_string().contains("sucio"), "{err}");
}

#[test]
fn prepara_sucio_sale_del_git_doblado() {
    let tmp = repo();
    std::fs::write(tmp.path().join("Cargo.toml"), "[workspace]\n").expect("manifiesto");
    let git = double(Ok("M scripts/relay.py"), Ok("abc1234"), Ok(&"a".repeat(40)));
    let err = build::prepara(&git, tmp.path()).expect_err("sucio");
    assert!(err.to_string().contains("sucio"), "{err}");
}

#[test]
fn prepara_version_corta_sale_del_commit_doblado() {
    let tmp = repo();
    std::fs::write(tmp.path().join("Cargo.toml"), "[workspace]\n").expect("manifiesto");
    let git = double(Ok(""), Ok("abc1234"), Ok(&"f".repeat(40)));
    let version = build::prepara(&git, tmp.path()).expect("prepara");
    assert_eq!(version.corta, "abc1234");
    assert_eq!(version.larga, "f".repeat(40));
}

#[test]
fn prepara_reconoce_los_marcadores_vivos_del_checkout() {
    // Bug 1 (PY-REFS-RESIDUO): `scripts/relay.py` no longer exists, so it
    // must not mark the checkout. The workspace manifest or the project
    // config does; a tree with neither is refused before git runs.
    let git_ok = || double(Ok(""), Ok("abc1234"), Ok(&"f".repeat(40)));
    let tmp = repo();
    std::fs::write(tmp.path().join("Cargo.toml"), "[workspace]\n").expect("manifiesto");
    let version = build::prepara(&git_ok(), tmp.path()).expect("el manifiesto marca checkout");
    assert_eq!(version.corta, "abc1234");
    let tmp = repo();
    let conf = tmp.path().join(".agent-relay");
    std::fs::create_dir_all(&conf).expect("dir de config");
    std::fs::write(conf.join("proyecto.toml"), "skill_min = \"0.10.0\"\n").expect("config");
    let version = build::prepara(&git_ok(), tmp.path()).expect("la config marca checkout");
    assert_eq!(version.corta, "abc1234");
    let tmp = repo();
    std::fs::create_dir_all(tmp.path().join("scripts")).expect("scripts");
    std::fs::write(tmp.path().join("scripts").join("relay.py"), "x\n").expect("viejo marcador");
    let err = build::prepara(&git_ok(), tmp.path()).expect_err("el viejo marcador ya no vale");
    assert!(err.to_string().contains("no es el checkout"), "{err}");
}
