//! `lineas_abrir::abrir` against a real repo: worktree, branch, lock, marker
//! and record; reuse by its PM; the refusals.
#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

use relay_request::lineas_abrir::{abrir, directorio};
use serde_json::Value;

fn git(dir: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).trim().to_string(),
    )
}

struct Caso {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    repo: String,
    base: String,
}

/// A project with origin/main and a management inbox where `PM-test` has a session.
fn caso() -> Caso {
    let tmp = tempfile::tempdir().unwrap();
    let raiz = relay_core::fs::canonical(tmp.path()).unwrap();
    let (bare, repo, root) = (raiz.join("o.git"), raiz.join("app"), raiz.join("g/inbox"));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join(".pm-sessions.json"),
        r#"{"PM-test": {"id": "ses-1"}}"#,
    )
    .unwrap();
    git(
        &raiz,
        &["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()],
    );
    git(
        &raiz,
        &[
            "clone",
            "-q",
            &relay_core::fs::url_git_local(&bare),
            repo.to_str().unwrap(),
        ],
    );
    std::fs::write(repo.join("a.txt"), "base\n").unwrap();
    git(&repo, &["add", "a.txt"]);
    git(&repo, &["commit", "-q", "-m", "base"]);
    git(&repo, &["push", "-q", "origin", "HEAD:main"]);
    git(&repo, &["fetch", "-q", "origin"]);
    let base = git(&repo, &["rev-parse", "origin/main"]).1;
    Caso {
        _tmp: tmp,
        root,
        repo: repo.to_string_lossy().to_string(),
        base,
    }
}

fn abre(c: &Caso, nombre: &str, pm: &str) -> Result<Value, String> {
    abrir(
        &c.root,
        nombre,
        pm,
        &c.repo,
        &c.base,
        "relay wake --pm ALTA",
    )
}

#[test]
fn opening_creates_the_locked_worktree_marker_and_record() {
    let c = caso();
    let hecho = abre(&c, "x", "PM-test").unwrap();
    assert_eq!(hecho["nueva"], true);
    let ln = &hecho["linea"];
    let dir = directorio(Path::new(&c.repo), "x");
    assert_eq!(ln["directory"], dir.to_string_lossy().as_ref());
    assert_eq!(ln["branch"], "pm/x");
    assert_eq!(ln["base"], c.base.as_str());
    assert_eq!(ln["id"], "linea-x");
    assert_eq!(ln["pm"], "PM-test");
    assert_eq!(git(&dir, &["rev-parse", "HEAD"]).1, c.base);
    let lista = git(Path::new(&c.repo), &["worktree", "list", "--porcelain"]).1;
    // porcelain C-quotes a reason with non-ASCII bytes: only the lock is checked.
    let bloque = lista
        .split("\n\n")
        .find(|b| b.contains(dir.to_str().unwrap()))
        .unwrap();
    assert!(bloque.lines().any(|l| l.starts_with("locked")), "{lista}");
    let gitdir = git(&dir, &["rev-parse", "--absolute-git-dir"]).1;
    let marker: Value = serde_json::from_str(
        &std::fs::read_to_string(Path::new(&gitdir).join("scrum-dev.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(&marker, ln);
    // FUENTE-UNICA-S8: the record lives in eventos.db, no .lineas file.
    let registro = relay_request::lineas::leer(&c.root, "x").unwrap();
    assert_eq!(&registro, ln);
    assert!(!c.root.join(".lineas/x.json").exists());
}

#[test]
fn its_pm_gets_the_active_line_back_and_another_pm_is_refused() {
    let c = caso();
    let primera = abre(&c, "x", "PM-test").unwrap();
    let otra = abre(&c, "x", "PM-test").unwrap();
    assert_eq!(otra["nueva"], false);
    assert_eq!(otra["linea"], primera["linea"]);
    std::fs::write(
        c.root.join(".pm-sessions.json"),
        r#"{"PM-test": {"id": "a"}, "PM-otro": {"id": "b"}}"#,
    )
    .unwrap();
    assert_eq!(
        abre(&c, "x", "PM-otro").unwrap_err(),
        "la línea x ya es de PM-test"
    );
}

#[test]
fn a_pm_without_a_session_gets_the_command_that_registers_it() {
    let c = caso();
    let err = abre(&c, "x", "PM-nuevo").unwrap_err();
    assert!(
        err.starts_with("PM-nuevo no tiene sesión registrada en "),
        "{err}"
    );
    assert!(
        err.ends_with("Créala tú, no se le pide al dueño: relay wake --pm ALTA"),
        "{err}"
    );
    assert!(!directorio(Path::new(&c.repo), "x").exists());
}

#[test]
fn an_existing_branch_or_directory_is_refused_without_touching_them() {
    let c = caso();
    git(Path::new(&c.repo), &["branch", "pm/y", &c.base]);
    let err = abre(&c, "y", "PM-test").unwrap_err();
    assert_eq!(
        err,
        "la rama pm/y ya existe; ciérrala con cerrar --linea o elige otro nombre"
    );
    assert!(!c.root.join(".lineas/y.json").exists());
    let dir = directorio(Path::new(&c.repo), "z");
    std::fs::create_dir_all(&dir).unwrap();
    assert_eq!(
        abre(&c, "z", "PM-test").unwrap_err(),
        format!("ya existe {}", dir.display())
    );
}

/// Was `test_descartar_reabrir_publicar_mismo_nombre_desde_main_sin_archivo`:
/// a discarded line reopens under the same name from main, without its old tip.
#[test]
fn a_discarded_line_reopens_from_main_without_its_old_history() {
    let c = caso();
    let dir = directorio(Path::new(&c.repo), "x");
    abre(&c, "x", "PM-test").unwrap();
    assert!(
        git(
            &dir,
            &["commit", "-q", "--allow-empty", "-m", "historia propia"]
        )
        .0
    );
    let propio = git(&dir, &["rev-parse", "HEAD"]).1;
    let sin_gh = |_: &Path, _: &[&str]| -> Result<String, String> { Ok("{}".to_string()) };
    let r =
        relay_request::lineas_descarte::descartar_linea_con(&c.root, "x", "inválida", "f", &sin_gh)
            .unwrap();
    assert_eq!(r["linea"]["sha_final"], propio.as_str());
    assert_eq!(
        git(Path::new(&c.repo), &["branch", "--list", "archive/*"]).1,
        ""
    );
    let hecho = abre(&c, "x", "PM-test").unwrap();
    assert_eq!(hecho["linea"]["branch"], "pm/x");
    assert_eq!(git(&dir, &["rev-parse", "HEAD"]).1, c.base);
    assert!(
        !git(
            Path::new(&c.repo),
            &["merge-base", "--is-ancestor", &propio, "pm/x"]
        )
        .0
    );
}
