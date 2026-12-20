//! TESTS-EN-EL-HOOK: `relay tests resumen` reads the complete log the shared
//! dev hook left in the worktree and prints the failure summary (whole panic
//! included), what the gate selection would run that the run did not cover,
//! and whether a red also fails on main or is a known flaky. What it cannot
//! compute is said in one line and recorded in the hook log.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::testkit::repo::{Builder, Repo};
use serde_json::json;
use std::path::PathBuf;
use std::process::Command;

const CONFIG: &str = "fallos_conocidos = \"known.txt\"\n\
[seleccion]\n\
unidades = \"crates\"\n\
grafo = \"cargo\"\n\
por_unidad = \"-p {unidad}\"\n\
todas = \"--workspace\"\n";

/// Two crates where `b` depends on `a`, a known-failure list, and the
/// selection config: a diff under `crates/a` reaches both units.
fn mundo() -> Repo {
    Repo::with(
        Builder::new()
            .config(CONFIG)
            .files(&[
                ("crates/a/Cargo.toml", "[package]\nname = \"a\"\nversion = \"0.1.0\"\n"),
                ("crates/a/src/lib.rs", "pub fn a() {}\n"),
                (
                    "crates/b/Cargo.toml",
                    "[package]\nname = \"b\"\nversion = \"0.1.0\"\n[dependencies]\na = { path = \"../a\" }\n",
                ),
                ("crates/b/src/lib.rs", "pub fn b() {}\n"),
                ("known.txt", "alpha::m::test_red\n"),
            ]),
    )
    .expect("fixture repo")
}

fn log(repo: &Repo, texto: &str) -> String {
    let ruta = repo.base().join("suite.log");
    std::fs::write(&ruta, texto).expect("log");
    ruta.to_string_lossy().into_owned()
}

fn resumen(repo: &Repo, log: &str, comando: &str, extra: &[&str]) -> (i32, String) {
    let out = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_relay")))
        .arg("tests")
        .arg("resumen")
        .arg("--log")
        .arg(log)
        .arg("--codigo")
        .arg("1")
        .arg("--worktree")
        .arg(repo.app())
        .arg("--comando")
        .arg(comando)
        .args(extra)
        .current_dir(repo.app())
        .env("SCRUM_GESTION", repo.base().join("gestion"))
        .output()
        .expect("relay runs");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

#[test]
fn a_red_keeps_its_whole_panic_and_names_the_known_flaky() {
    let repo = mundo();
    // Uncommitted edit under crates/b: the selection reaches b only.
    std::fs::write(
        repo.app().join("crates/b/src/lib.rs"),
        "pub fn b() { roto }\n",
    )
    .expect("edit");
    let log = log(
        &repo,
        "running 2 tests\n\
         test alpha::m::test_green ... ok\n\
         test alpha::m::test_red ... FAILED\n\
         failures:\n\
         \x20   alpha::m::test_red\n\
         thread 'alpha::m::test_red' panicked at crates/a/src/lib.rs:10:5:\n\
         assertion `left == right` failed\n\
         \x20 left: 1\n\
         \x20right: 2\n\
         note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n\
         test result: FAILED. 1 passed; 1 failed; 0 ignored\n",
    );
    let (code, out) = resumen(&repo, &log, "cargo nextest run -p b", &[]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("alpha::m::test_red"), "{out}");
    assert!(
        out.contains("assertion `left == right` failed")
            && out.contains("left: 1")
            && out.contains("right: 2"),
        "the panic message is whole: {out}"
    );
    assert!(out.contains("flaky conocido"), "{out}");
    assert!(out.contains("cubriste lo que el gate va a correr"), "{out}");
    assert!(out.contains(&log), "the log path is in the summary: {out}");
}

#[test]
fn the_line_names_the_units_the_run_did_not_cover() {
    let repo = mundo();
    // A diff under crates/b reaches b only: a run of `-p a` did not cover it.
    std::fs::write(
        repo.app().join("crates/b/src/lib.rs"),
        "pub fn b() { roto }\n",
    )
    .expect("edit");
    let log = log(&repo, "test x ... FAILED\nexit 1\n");
    let (code, out) = resumen(&repo, &log, "cargo nextest run -p a", &[]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("el gate correría además: -p b"), "{out}");
    let (_, out) = resumen(&repo, &log, "cargo nextest run -p a -p b", &[]);
    assert!(out.contains("cubriste lo que el gate va a correr"), "{out}");
}

#[test]
fn a_red_also_failing_on_main_is_named_from_the_book_row() {
    let repo = mundo();
    let gestion = repo.base().join("gestion");
    std::fs::create_dir_all(&gestion).expect("gestion");
    let tree = repo.git(&["rev-parse", "HEAD^{tree}"]).expect("tree");
    relay_log::gate::record_at(
        &gestion,
        &json!({"tree": tree.trim(), "modo": "completa", "fallos": ["alpha::m::test_red"]}),
    )
    .expect("book row");
    let log = log(&repo, "test alpha::m::test_red ... FAILED\nexit 1\n");
    let (_, out) = resumen(&repo, &log, "cargo nextest run -p a", &[]);
    assert!(out.contains("también falla en main"), "{out}");
}

#[test]
fn what_it_cannot_compute_is_said_and_recorded() {
    let repo = Repo::with(Builder::new().config("[topes]\n")).expect("fixture repo");
    let log = log(&repo, "test x ... FAILED\nexit 1\n");
    let registro = repo.base().join("inbox/.bloqueos.log");
    let extra = [
        "--registro",
        registro.to_str().expect("utf8"),
        "--sesion",
        "s1",
    ];
    let (code, out) = resumen(&repo, &log, "cargo test", &extra);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("no pude calcular los tests afectados: el proyecto no declara [seleccion]"),
        "{out}"
    );
    let texto = std::fs::read_to_string(&registro).expect("registro");
    assert!(texto.contains("tests-contexto"), "{texto}");
    assert!(
        texto.contains("no pude calcular los tests afectados"),
        "{texto}"
    );
}
