//! The native presign over a real repo (replaces the git half of the Python
//! `prefirma.chequear` and `lock_scan.borrados_por_shas`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_engine::prefirma::{borrados_por_shas, chequear};
use relay_git::arbol::GitCli;
use std::path::Path;
use std::process::Command;

fn git(repo: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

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
    git(d.path(), &["init", "-q", "-b", "main"]);
    git(d.path(), &["config", "user.email", "t@t"]);
    git(d.path(), &["config", "user.name", "t"]);
    d
}

#[test]
fn sin_repo_o_con_shas_falsos_pasa_sin_detalles() {
    let d = tempfile::tempdir().unwrap();
    let s = chequear(&GitCli, d.path(), "a", "b", &[]);
    assert!(s.ok && s.detalles.is_empty() && s.avisos.is_empty());
    let r = repo();
    commit(r.path(), "a.txt", "x\n");
    assert!(chequear(&GitCli, r.path(), "deadbeef", "HEAD", &[]).ok);
}

#[test]
fn conflicto_devuelve_y_assert_borrado_se_cita() {
    let d = repo();
    let p = d.path();
    commit(
        p,
        "tests/test_x.py",
        "def test_a():\n    assert 1 == 1\n    assert 2 == 2\n",
    );
    let base = commit(p, "a.txt", "uno\n");
    git(p, &["checkout", "-qb", "pr"]);
    commit(p, "tests/test_x.py", "def test_a():\n    assert 1 == 1\n");
    let head = commit(p, "a.txt", "pr\n");
    git(p, &["checkout", "-q", "main"]);
    let main = commit(p, "a.txt", "main\n");

    let borrados = borrados_por_shas(&GitCli, p, std::slice::from_ref(&head), "tests/*");
    assert!(borrados.is_empty(), "head commit only touches a.txt");
    let s = chequear(&GitCli, p, &main, &head, &[]);
    assert!(!s.ok);
    assert!(
        s.devoluciones.iter().any(|d| d.contains("a.txt")),
        "{:?}",
        s.devoluciones
    );

    let todos: Vec<String> = git(p, &["rev-list", &format!("{base}..{head}")])
        .lines()
        .map(str::to_string)
        .collect();
    let s = chequear(&GitCli, p, &base, &head, &todos);
    assert!(s.ok, "{:?}", s.devoluciones);
    assert!(
        s.avisos
            .iter()
            .any(|a| a.contains("tests/test_x.py: assert 2 == 2")),
        "{:?}",
        s.avisos
    );
}

#[test]
fn prefirma_de_pr_sin_proyecto_o_head_pasa_vacia() {
    use relay_engine::prefirma::prefirma_de_pr;
    use serde_json::json;
    assert!(
        prefirma_de_pr(&GitCli, &json!({}), &json!({"pr_head": "x"}))
            .detalles
            .is_empty()
    );
    let d = repo();
    let p = d.path().to_str().unwrap();
    let base = commit(d.path(), "a.txt", "x\n");
    let s = prefirma_de_pr(&GitCli, &json!({"project": p, "base": base}), &json!({}));
    assert!(s.ok && s.detalles.is_empty());
    let head = commit(d.path(), "b.txt", "y\n");
    let s = prefirma_de_pr(
        &GitCli,
        &json!({"project": p, "base": base}),
        &json!({"pr_head": head}),
    );
    assert!(s.ok, "{:?}", s.devoluciones);
}
