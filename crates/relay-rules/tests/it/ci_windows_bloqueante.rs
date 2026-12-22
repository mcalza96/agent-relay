//! WIN-CI-BLOQUEANTE: Windows runs the full suite as a mandatory check.
//!
//! The job that enforces it lives in `.github/workflows/ci.yml`; this test is
//! the regression lock. Before this ticket the workflow had a separate
//! `windows-check` job with `continue-on-error: true` (a red Windows run never
//! failed the run), so the first assertion below failed on main: Windows was
//! not in the `suite` matrix.
#![allow(clippy::expect_used)]

use std::path::Path;

fn ci() -> String {
    let ruta = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.github/workflows/ci.yml");
    std::fs::read_to_string(&ruta).expect("el workflow de CI se lee")
}

/// The lines of one top-level job (`  suite:`), up to the next job.
fn job<'a>(texto: &'a str, nombre: &str) -> Vec<&'a str> {
    let cabecera = format!("  {nombre}:");
    let mut dentro = false;
    let mut bloque = Vec::new();
    for linea in texto.lines() {
        if linea.trim_end() == cabecera {
            dentro = true;
            continue;
        }
        if !dentro {
            continue;
        }
        if !linea.trim().is_empty() && !linea.starts_with("    ") {
            break;
        }
        bloque.push(linea);
    }
    bloque
}

#[test]
fn windows_runs_the_full_suite_and_macos_is_left_to_the_local_gate() {
    let texto = ci();
    let suite = job(&texto, "suite");
    assert!(
        suite.iter().any(|l| l.contains("windows-latest")),
        "Windows en la matriz de `suite`: {suite:?}"
    );
    // macOS runs the full suite in the local gate before every merge; a
    // hosted macOS job would only repeat it.
    assert!(
        !suite.iter().any(|l| l.contains("macos-latest")),
        "macOS no se repite en CI: lo cubre el gate local: {suite:?}"
    );
    assert!(
        suite
            .iter()
            .any(|l| l.contains("cargo nextest run --workspace --profile ci")),
        "el job corre la suite de nextest sobre el workspace: {suite:?}"
    );
}

fn release() -> String {
    let ruta = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.github/workflows/release.yml");
    std::fs::read_to_string(&ruta).expect("el workflow de release se lee")
}

#[test]
fn release_publishes_an_experimental_windows_package() {
    let texto = release();
    let bloque = job(&texto, "build-windows");
    assert!(
        bloque.iter().any(|l| l.contains("windows-latest")),
        "un trabajo en windows-latest: {bloque:?}"
    );
    assert!(
        bloque.iter().any(|l| l.trim() == "continue-on-error: true"),
        "si Windows falla, la release sale igual: {bloque:?}"
    );
    assert!(
        bloque
            .iter()
            .any(|l| l.contains("cargo build --release -p relay-cli")),
        "compila relay-cli en modo release: {bloque:?}"
    );
    assert!(
        bloque
            .iter()
            .any(|l| l.contains("--plataforma windows-x86_64")),
        "arma el paquete con relay dist build: {bloque:?}"
    );
    assert!(
        texto.contains("relay-windows-x86_64.tar.gz"),
        "publica el tarball de Windows"
    );
    let publicar = job(&texto, "release");
    assert!(
        publicar.iter().any(|l| l.contains("build-windows")),
        "la release espera al trabajo de Windows: {publicar:?}"
    );
}

#[test]
fn no_job_hides_windows_behind_continue_on_error() {
    let texto = ci();
    // The key, not the word: a comment may (and does) mention the old flag.
    assert!(
        !texto
            .lines()
            .any(|l| l.trim_start().starts_with("continue-on-error")),
        "un rojo de Windows no se oculta con continue-on-error"
    );
    assert!(
        !texto.lines().any(|l| l.trim_end() == "  windows-check:"),
        "Windows ya no es un job aparte no obligatorio"
    );
}
