//! Adapter fallback for `dist build` (RUST-92-DIST, R2).
//!
//! A repo with `scripts/` only still yields a closed `relay.pyz`, taking
//! `adapters/` from the building checkout's commit — the regression lock
//! for `test_e2e_cableado_y_puerta` (G-2924).

#![allow(clippy::expect_used)]

use relay_dist::build;
use std::path::Path;

fn repo() -> tempfile::TempDir {
    tempfile::tempdir().expect("tempdir")
}

fn cuerpo(zip: &[u8], nombre: &str) -> Vec<u8> {
    let marca = nombre.to_string().into_bytes();
    let mut p = 0;
    while p + 30 < zip.len() {
        if &zip[p..p + 4] != b"PK\x03\x04" {
            break;
        }
        let largo_nombre = u16::from_le_bytes([zip[p + 26], zip[p + 27]]) as usize;
        let largo_extra = u16::from_le_bytes([zip[p + 28], zip[p + 29]]) as usize;
        let tamano =
            u32::from_le_bytes([zip[p + 18], zip[p + 19], zip[p + 20], zip[p + 21]]) as usize;
        let nombra = &zip[p + 30..p + 30 + largo_nombre];
        let inicio = p + 30 + largo_nombre + largo_extra;
        if nombra == marca.as_slice() {
            return zip[inicio..inicio + tamano].to_vec();
        }
        p += inicio + tamano;
    }
    panic!("{nombre} no esta en el zip");
}

/// Fixture repo with `scripts/` only (like the e2e fixture): no tests,
/// no `adapters/`.
fn armar_solo_scripts(dir: &Path) {
    for d in ["scripts", "scripts/cli", "scripts/core"] {
        std::fs::create_dir_all(dir.join(d)).expect("mkdir");
    }
    relay_core::testkit::git::init(
        dir,
        "scripts/relay.py",
        "def main(argv=None):\n    return 0\n",
    )
    .expect("init");
    for (archivo, contenido) in [
        ("scripts/cli/relay.py", "MAIN = 1\n"),
        ("scripts/core/layout.py", "LAYERS = {'core': 0}\n"),
    ] {
        relay_core::testkit::git::cometer(dir, archivo, contenido, "suma").expect("cometer");
    }
    // Bug 1 (PY-REFS-RESIDUO): checkout marker (untracked: invisible to the
    // dirt check and to `ls-files`).
    std::fs::write(dir.join("Cargo.toml"), "[workspace]\n").expect("manifiesto");
}

/// Building checkout carrying `adapters/`: committed content is the
/// commit's, whatever the worktree says afterwards.
fn armar_respaldo(dir: &Path) {
    for d in ["scripts", "adapters/a", "adapters/lib"] {
        std::fs::create_dir_all(dir.join(d)).expect("mkdir");
    }
    relay_core::testkit::git::init(
        dir,
        "scripts/relay.py",
        "def main(argv=None):\n    return 0\n",
    )
    .expect("init");
    relay_core::testkit::git::cometer(dir, "adapters/a/b.py", "B = 1\n", "adapters")
        .expect("cometer");
    // Bug 1 (PY-REFS-RESIDUO): checkout marker (untracked).
    std::fs::write(dir.join("Cargo.toml"), "[workspace]\n").expect("manifiesto");
}

#[test]
fn construye_toma_adapters_del_respaldo() {
    let repo = repo();
    armar_solo_scripts(repo.path());
    let respaldo_dir = tempfile::tempdir().expect("respaldo");
    armar_respaldo(respaldo_dir.path());
    let salida = repo.path().join("dist");
    let git = relay_git::GitCli;
    let hecho =
        build::construye(&git, repo.path(), &salida, Some(respaldo_dir.path())).expect("construye");
    let pyz = std::fs::read(&hecho.pyz).expect("pyz");
    assert_eq!(cuerpo(&pyz, "adapters/a/b.py"), b"B = 1");
    assert_eq!(cuerpo(&pyz, "cli/relay.py"), b"MAIN = 1\n");
}

#[test]
fn respaldo_empaqueta_el_commit_aunque_este_sucio() {
    let repo = repo();
    armar_solo_scripts(repo.path());
    let respaldo_dir = tempfile::tempdir().expect("respaldo");
    armar_respaldo(respaldo_dir.path());
    // The building checkout goes dirty AFTER the commit: the package
    // must still carry the committed bytes (parity with `git archive HEAD`).
    std::fs::write(respaldo_dir.path().join("adapters/a/b.py"), "SUCIO = 1\n").expect("sucia");
    let salida = repo.path().join("dist");
    let git = relay_git::GitCli;
    let hecho =
        build::construye(&git, repo.path(), &salida, Some(respaldo_dir.path())).expect("construye");
    let pyz = std::fs::read(&hecho.pyz).expect("pyz");
    assert_eq!(cuerpo(&pyz, "adapters/a/b.py"), b"B = 1");
}

#[test]
fn manifiesto_con_respaldo_lista_adapters_ajenos() {
    let repo = repo();
    armar_solo_scripts(repo.path());
    let respaldo_dir = tempfile::tempdir().expect("respaldo");
    armar_respaldo(respaldo_dir.path());
    let carga = serde_json::json!({
        "op": "dist.manifiesto",
        "repo": repo.path(),
        "respaldo": respaldo_dir.path(),
    });
    let respuesta = build::atender(&carga).expect("atiende");
    let manifiesto = respuesta
        .get("manifiesto")
        .and_then(|v| v.as_str())
        .expect("manifiesto");
    assert!(manifiesto.contains("adapters/a/b.py"), "{manifiesto}");
    assert!(manifiesto.contains("cli/relay.py"), "{manifiesto}");
}
