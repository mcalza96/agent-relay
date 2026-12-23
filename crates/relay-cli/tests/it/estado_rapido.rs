//! ESTADO-LENTO: `relay estado --rol <PM>` must not spawn one `git` per
//! ticket. The PM section never used the board derivation, but the
//! command built it anyway — and `tablero_de` pays a
//! `merge-tree`/`rev-parse` pair per receipt whose commit is not on
//! `origin/main`. A counting `git` double on `PATH` pins the number of
//! processes: it must stay constant when the ticket count grows.
//!
//! The double counts only `git` calls directed at the fixture repo
//! (`RELAY_GIT_SOLO_REPO`): every `relay` command first runs the skill
//! freshness gate, whose `git` calls target the skill checkout and vary
//! with its state — counting those made this test flaky (G-3593).

#![allow(clippy::unwrap_used, clippy::expect_used)]
use std::path::{Path, PathBuf};
use std::process::Command;

fn git(repo: &Path, args: &[&str]) {
    let salida = Command::new("git")
        .args([
            "-C",
            &repo.to_string_lossy(),
            "-c",
            "user.email=t@t",
            "-c",
            "user.name=t",
        ])
        .args(args)
        .env("GIT_AUTHOR_DATE", "2026-12-01T00:00:00Z")
        .env("GIT_COMMITTER_DATE", "2026-12-01T00:00:00Z")
        .output()
        .unwrap();
    assert!(
        salida.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&salida.stderr)
    );
}

fn git_text(repo: &Path, args: &[&str]) -> String {
    let salida = Command::new("git")
        .args(["-C", &repo.to_string_lossy()])
        .args(args)
        .output()
        .unwrap();
    assert!(
        salida.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&salida.stderr)
    );
    String::from_utf8_lossy(&salida.stdout).trim().to_string()
}

/// A repo whose `side` commit is not on `origin/main`: every receipt
/// pointing at it fails the rev-list check and, on the unfixed code,
/// pays the `fusion_vacia` git pair.
fn repo_fixture(base: &Path) -> (PathBuf, String) {
    let repo = base.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-b", "main", "-q"]);
    std::fs::write(repo.join("a.txt"), "a\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "a"]);
    git(&repo, &["checkout", "-qb", "side"]);
    std::fs::write(repo.join("b.txt"), "b\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "b"]);
    let side = git_text(&repo, &["rev-parse", "HEAD"]);
    git(&repo, &["checkout", "-q", "main"]);
    git(&repo, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    (repo, side)
}

fn gestion_fixture(base: &Path, nombre: &str, n: usize, repo: &Path, sha: &str) -> PathBuf {
    let gestion = base.join(nombre);
    let epica = gestion.join("epic-x");
    std::fs::create_dir_all(epica.join("tickets")).unwrap();
    std::fs::create_dir_all(gestion.join("inbox/.lanzar")).unwrap();
    let mut filas = String::from(
        "# STATUS\n\n| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n\
         |---|---|---|---|---|---|---|\n",
    );
    for i in 1..=n {
        let ticket = format!("T-{i}");
        filas.push_str(&format!(
            "| {ticket} titulo | PM-a | — | pending 2026-12-09 | — | — | 2026-12-09 |\n"
        ));
        let recibo = serde_json::json!({
            "id": format!("{ticket}--PM-a--1"),
            "ticket": ticket,
            "status": "reported",
            "commit": sha,
            "project": repo.to_string_lossy(),
        });
        std::fs::write(
            gestion.join(format!("inbox/.lanzar/{ticket}--PM-a--1.delivery")),
            recibo.to_string(),
        )
        .unwrap();
    }
    std::fs::write(epica.join("STATUS.md"), filas).unwrap();
    gestion
}

/// The real `git` the double delegates to, resolved on this process's
/// PATH (never the shim dir): `/usr/bin/git` does not exist on Windows.
fn real_git(sin: &Path) -> String {
    let previo = std::env::var_os("PATH").unwrap_or_default();
    for dir in std::env::split_paths(&previo) {
        if dir == sin {
            continue;
        }
        for nombre in ["git", "git.exe"] {
            let candidato = dir.join(nombre);
            if candidato.is_file() {
                return candidato.to_string_lossy().into_owned();
            }
        }
    }
    panic!("no real git on PATH outside {}", sin.display())
}

fn shim_git(base: &Path) -> PathBuf {
    let dir = base.join("shim");
    std::fs::create_dir_all(&dir).unwrap();
    // The double goes through testkit: an extensionless shebang `git` is
    // not spawnable on Windows; there it is `git.cmd`, which applies the
    // same counting conditions (solo repo in argv or cwd, either spelling)
    // and delegates to `$RELAY_GIT_REAL`.
    relay_core::testkit::bin::write_double(
        &dir,
        "git",
        "#!/bin/sh\n\
         contar=0\n\
         [ -z \"$RELAY_GIT_SOLO_REPO\" ] && contar=1\n\
         case \"$*\" in *\"$RELAY_GIT_SOLO_REPO\"*) contar=1 ;; esac\n\
         case \"$PWD\" in \"$RELAY_GIT_SOLO_REPO\"|\"$RELAY_GIT_SOLO_REPO\"/*) contar=1 ;; esac\n\
         [ \"$contar\" = 1 ] && printf 'x\\n' >> \"$RELAY_GIT_COUNT\"\n\
         exec \"$RELAY_GIT_REAL\" \"$@\"\n",
        "@echo off\r\n\
         setlocal EnableDelayedExpansion\r\n\
         set \"contar=0\"\r\n\
         if \"%RELAY_GIT_SOLO_REPO%\"==\"\" set \"contar=1\"\r\n\
         set \"solo=%RELAY_GIT_SOLO_REPO%\"\r\n\
         set \"solo=!solo:\\=/!\"\r\n\
         set \"args=%*\"\r\n\
         set \"args=!args:\\=/!\"\r\n\
         set \"cdir=%CD%\"\r\n\
         set \"cdir=!cdir:\\=/!\"\r\n\
         if not \"!solo!\"==\"\" echo !args!|findstr /L /C:\"!solo!\" >nul 2>&1 && set \"contar=1\"\r\n\
         if not \"!solo!\"==\"\" echo !cdir!|findstr /L /C:\"!solo!\" >nul 2>&1 && set \"contar=1\"\r\n\
         if \"%contar%\"==\"1\" echo x>>\"%RELAY_GIT_COUNT%\"\r\n\
         \"%RELAY_GIT_REAL%\" %*\r\n\
         exit /b %ERRORLEVEL%\r\n",
    );
    dir
}

fn correr_estado(gestion: &Path, shim: &Path, conteo: &Path, repo: &Path) -> usize {
    correr_estado_rol(gestion, shim, conteo, "PM-a", repo).1
}

fn correr_estado_rol(
    gestion: &Path,
    shim: &Path,
    conteo: &Path,
    rol: &str,
    repo: &Path,
) -> (Vec<u8>, usize) {
    let _ = std::fs::remove_file(conteo);
    let salida = Command::new(env!("CARGO_BIN_EXE_relay"))
        .args(["estado", &gestion.to_string_lossy(), "--rol", rol])
        .current_dir(gestion)
        .env("PATH", relay_core::testkit::bin::path_prepending(shim))
        .env("RELAY_GIT_REAL", real_git(shim))
        .env("RELAY_GIT_COUNT", conteo)
        .env("RELAY_GIT_SOLO_REPO", repo)
        .env("RELAY_DESDE_RUST", "1")
        .output()
        .unwrap();
    assert!(
        salida.status.success(),
        "estado: {}",
        String::from_utf8_lossy(&salida.stderr)
    );
    let n = std::fs::read_to_string(conteo).map_or(0, |s| s.lines().count());
    (salida.stdout, n)
}

#[test]
fn estado_pm_no_lanza_un_git_por_ticket() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    let (repo, sha) = repo_fixture(base);
    let shim = shim_git(base);
    let pocas = gestion_fixture(base, "g2", 2, &repo, &sha);
    let muchas = gestion_fixture(base, "g8", 8, &repo, &sha);
    let con_dos = correr_estado(&pocas, &shim, &base.join("conteo2"), &repo);
    let con_ocho = correr_estado(&muchas, &shim, &base.join("conteo8"), &repo);
    assert_eq!(
        con_dos, con_ocho,
        "los procesos git de `estado` crecieron con los tickets: 2 tickets = {con_dos}, \
         8 tickets = {con_ocho}"
    );
    assert!(
        con_ocho <= 10,
        "constante esperada de pocos procesos, no {con_ocho}"
    );
}

/// The PO section still derives the tickets its decision plans name
/// (the restriction must not starve `planes_lineas`).
#[test]
fn estado_po_sigue_derivando_los_tickets_de_sus_planes() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    let (repo, sha) = repo_fixture(base);
    let shim = shim_git(base);
    let gestion = gestion_fixture(base, "gpo", 2, &repo, &sha);
    std::fs::create_dir_all(gestion.join("decisiones")).unwrap();
    std::fs::write(
        gestion.join("decisiones/plan.md"),
        "# Plan\n\ntickets: T-1\n",
    )
    .unwrap();
    let (stdout, n_fixture) =
        correr_estado_rol(&gestion, &shim, &base.join("conteopo"), "po", &repo);
    // The filtered count must see the PO board's own git (`rev-list` /
    // `merge-tree -C <repo>`): a filter that counts nothing would pass
    // the PM test vacuously.
    assert!(
        n_fixture > 0,
        "el doble debio contar el git de la fixture en la ruta PO, conto {n_fixture}"
    );
    let texto = String::from_utf8_lossy(&stdout);
    assert!(texto.starts_with("PO:"), "{texto}");
    assert!(
        texto.contains("plan plan.md: 0/1 en main; sigue T-1 (in progress)"),
        "{texto}"
    );
}
