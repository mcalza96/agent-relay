//! `candado.borrados` over a real git repo: a deleted assertion in a test
//! path refuses without a reason, passes with one, and a non-test file or a
//! commit that only adds never asks for one.

#![allow(clippy::unwrap_used)]

use relay_gate::borrados::{revisar, Salida};
use relay_git::arbol::{FalsoGit, GitCli};
use std::path::Path;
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

fn commit(dir: &Path, path: &str, body: &str) -> String {
    let file = dir.join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, body).unwrap();
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", path]);
    git(dir, &["rev-parse", "HEAD"])
}

const GLOBS: &str = "tests/test_*.py";
const TEST: &str = "def test_a(self):\n    self.assertEqual(1, 1)\n    self.assertTrue(True)\n";

#[test]
fn a_deleted_assertion_refuses_without_reason_and_passes_with_one() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();
    git(repo, &["init", "-q", "-b", "main"]);
    let main = commit(repo, "tests/test_a.py", TEST);
    git(repo, &["update-ref", "refs/remotes/origin/main", &main]);
    let head = commit(
        repo,
        "tests/test_a.py",
        "def test_a(self):\n    self.assertTrue(True)\n",
    );
    match revisar(&GitCli, repo, &head, None, GLOBS).unwrap() {
        Salida::Rechazo(t, hallados) => {
            assert!(t.starts_with("candados: el PR borra"), "{t}");
            assert_eq!(hallados.len(), 1, "{hallados:?}");
            assert_eq!(hallados[0].ruta, "tests/test_a.py");
            assert!(hallados[0].linea.contains("assertEqual"), "{hallados:?}");
        }
        otra => panic!("{otra:?}"),
    }
    assert_eq!(
        revisar(&GitCli, repo, &head, Some("  refactor  "), GLOBS).unwrap(),
        Salida::Pasa(Some("refactor".to_string()))
    );
    assert_eq!(
        revisar(&GitCli, repo, &head, None, "otros/test_*.py").unwrap(),
        Salida::Pasa(None)
    );
}

/// D-334 wins over the lock rule: a head that both deletes an assertion and
/// adds a lone test file is `Tipos` with and without a seal, never `Rechazo`
/// (which a `candados_ok` seal would lift).
#[test]
fn a_type_violation_wins_over_a_deleted_assertion_and_its_seal() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();
    git(repo, &["init", "-q", "-b", "main"]);
    let main = commit(repo, "tests/test_a.py", TEST);
    git(repo, &["update-ref", "refs/remotes/origin/main", &main]);
    std::fs::write(
        repo.join("tests/test_a.py"),
        "def test_a(self):\n    self.assertTrue(True)\n",
    )
    .unwrap();
    // The new test file trips rule 1 (no paired module) in the same head.
    let head = commit(
        repo,
        "tests/test_b.py",
        "def test_b(self):\n    assert True\n",
    );
    for sello in [None, Some("refactor")] {
        match revisar(&GitCli, repo, &head, sello, GLOBS).unwrap() {
            Salida::Tipos(t) => assert!(t.contains("test-types rule 1"), "{t}"),
            otra => panic!("{sello:?}: {otra:?}"),
        }
    }
}

#[test]
fn an_added_assertion_or_an_unknown_head_never_asks_for_a_reason() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();
    git(repo, &["init", "-q", "-b", "main"]);
    let main = commit(repo, "tests/test_a.py", TEST);
    git(repo, &["update-ref", "refs/remotes/origin/main", &main]);
    // A new test file alone would trip test-types rule 1 (D-334), which
    // is not what this test probes: the delivery also touches a
    // non-test module, so the check passes and only the lock verdict
    // below is exercised.
    commit(repo, "src/b.py", "VALOR = 2\n");
    let head = commit(repo, "tests/test_b.py", TEST);
    assert_eq!(
        revisar(&GitCli, repo, &head, None, GLOBS).unwrap(),
        Salida::Pasa(None)
    );
    assert!(revisar(&GitCli, repo, "deadbeef", None, GLOBS).is_err());
}

// BORRAR-FUNCIONES-AL-DUENO (punto 2): `leer` agrega al mismo diff neto
// las funciones borradas, sin otra llamada a git.
#[test]
fn leer_lista_las_funciones_borradas_del_diff_neto() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();
    git(repo, &["init", "-q", "-b", "main"]);
    let main = commit(
        repo,
        "src/a.py",
        "def viejo():\n    pass\n\n\ndef queda():\n    pass\n",
    );
    git(repo, &["update-ref", "refs/remotes/origin/main", &main]);
    let head = commit(repo, "src/a.py", "def queda():\n    pass\n");
    let lectura = relay_gate::borrados::leer(&GitCli, repo, &main, &head, GLOBS).unwrap();
    assert_eq!(
        lectura.funciones,
        vec![relay_gate::candados::FuncionBorrada {
            ruta: "src/a.py".to_string(),
            nombre: "viejo".to_string(),
        }],
        "{lectura:?}"
    );
}

// PREFIRMA-DIFF-NETO: a net diff git could not print is an error, never
// "nothing deleted".
#[test]
fn a_failed_diff_is_an_error() {
    let git = FalsoGit::default()
        .con("rev-parse refs/remotes/origin/main", Ok("m"))
        .con("rev-parse h^{commit}", Ok("h"))
        .con("merge-base m h", Ok("b"))
        .con("diff --unified=3 b h --", Err("transient"));
    let error = revisar(&git, Path::new("/r"), "h", None, GLOBS).unwrap_err();
    assert!(error.contains("transient"), "{error}");
}
