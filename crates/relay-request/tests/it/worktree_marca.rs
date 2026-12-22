//! Migración de la marca del worktree: un worktree creado con el nombre
//! viejo queda reconocido por `metadata()` tras migrar, y una segunda
//! corrida no cambia nada. El nombre viejo vive solo en la migración
//! (`worktree_marca::migrar_marca`) y en este test.
#![allow(clippy::expect_used)]

use relay_core::testkit::repo::Repo;
use relay_request::worktree_marca::{gitdir, metadata, migrar_marca, MARKER};
use serde_json::json;
use std::path::{Path, PathBuf};

const MARCA_VIEJA: &str = "scrum-dev.json";

/// Fixture repo with one linked worktree on `dev/TK-1`; returns (repo, app, worktree dir).
fn mundo() -> (Repo, PathBuf, PathBuf) {
    let repo = Repo::new().expect("fixture repo");
    let app = repo.app().to_path_buf();
    let dir = repo.base().join("wt").join("TK-1");
    let dir_s = dir.to_string_lossy().to_string();
    repo.git(&["worktree", "add", "-q", "-b", "dev/TK-1", &dir_s, "main"])
        .expect("worktree add");
    (repo, app, dir)
}

fn marca(dir: &Path, id: &str) -> serde_json::Value {
    json!({"id": id, "directory": dir.to_string_lossy()})
}

#[test]
fn un_worktree_con_la_marca_vieja_queda_reconocido_tras_migrar() {
    let (_repo, app, dir) = mundo();
    let gd = gitdir(&dir).expect("gitdir del worktree");
    let vieja = gd.join(MARCA_VIEJA);
    std::fs::write(&vieja, marca(&dir, "TK-1").to_string()).expect("marca vieja");
    // El lector no tiene alias: sin migrar, no se reconoce.
    assert_eq!(metadata(&dir).expect("metadata"), None);

    assert_eq!(migrar_marca(&app).expect("migración"), 1);
    assert!(!vieja.exists(), "la marca vieja ya no está");
    let nueva = gd.join(MARKER);
    assert!(nueva.is_file(), "quedó la marca nueva");
    let datos = metadata(&dir)
        .expect("metadata tras migrar")
        .expect("reconocido tras migrar");
    assert_eq!(datos["id"], "TK-1");

    // Segunda corrida: idempotente, no cambia nada.
    let antes = std::fs::read_to_string(&nueva).expect("contenido");
    assert_eq!(migrar_marca(&app).expect("segunda corrida"), 0);
    assert_eq!(std::fs::read_to_string(&nueva).expect("contenido"), antes);
    assert!(!vieja.exists());
}

#[test]
fn si_existen_ambas_marcas_conserva_la_nueva_y_borra_la_vieja() {
    let (_repo, app, dir) = mundo();
    let gd = gitdir(&dir).expect("gitdir del worktree");
    let vieja = gd.join(MARCA_VIEJA);
    std::fs::write(&vieja, marca(&dir, "vieja").to_string()).expect("marca vieja");
    std::fs::write(gd.join(MARKER), marca(&dir, "nueva").to_string()).expect("marca nueva");

    assert_eq!(migrar_marca(&app).expect("migración"), 1);
    assert!(!vieja.exists(), "la vieja se borró");
    let datos = metadata(&dir)
        .expect("metadata")
        .expect("reconocido por la marca nueva");
    assert_eq!(datos["id"], "nueva", "se conservó la marca nueva");
}

/// A project folder that is not a checkout root must not reach the
/// repository around it: install tests run from `target/relay-tmp`, inside
/// a real worktree, and renamed the live markers of 35 worktrees.
#[test]
fn a_plain_folder_inside_a_repo_leaves_its_worktrees_alone() {
    let (_repo, app, dir) = mundo();
    let gd = gitdir(&dir).expect("gitdir del worktree");
    let vieja = gd.join(MARCA_VIEJA);
    std::fs::write(&vieja, marca(&dir, "TK-1").to_string()).expect("marca vieja");
    for base in [&app, &dir] {
        let suelta = base.join("target").join("proyecto");
        std::fs::create_dir_all(&suelta).expect("carpeta suelta");
        assert_eq!(migrar_marca(&suelta).expect("sin migrar"), 0);
    }
    assert!(vieja.is_file(), "the surrounding repository was touched");
    assert!(!gd.join(MARKER).exists());
}
