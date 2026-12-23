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
fn windows_runs_on_every_event_and_macos_only_in_the_daily_suite() {
    let texto = ci();
    let suite = job(&texto, "suite");
    assert!(
        suite.iter().any(|l| l.contains("windows-latest")),
        "Windows en la matriz de `suite`: {suite:?}"
    );
    // Hosted macOS runners queue for long: only the daily run uses them.
    assert!(
        suite
            .iter()
            .filter(|l| l.contains("macos-latest"))
            .all(|l| l.contains("github.event_name == 'schedule' &&"))
            && suite.iter().any(|l| l.contains("macos-latest")),
        "macOS runs only on schedule: {suite:?}"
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

fn skill() -> String {
    let ruta = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../SKILL.md");
    std::fs::read_to_string(&ruta).expect("SKILL.md se lee")
}

#[test]
fn release_workflow_has_a_manual_rehearsal_trigger() {
    let texto = release();
    assert!(
        texto
            .lines()
            .any(|l| l.trim_end() == "  workflow_dispatch:"),
        "una corrida manual lanza el ensayo sin crear otro workflow"
    );
    assert!(
        texto.contains("gh workflow run release.yml --ref"),
        "el comando del ensayo se explica al inicio del workflow"
    );
}

#[test]
fn release_job_publishes_only_from_a_version_tag() {
    let texto = release();
    let publicar = job(&texto, "release");
    assert!(
        publicar.iter().any(|l| {
            l.contains("if:")
                && l.contains("github.event_name == 'push'")
                && l.contains("startsWith(github.ref, 'refs/tags/v')")
        }),
        "publicar exige push con tag v* (un workflow_dispatch sobre un tag nunca publica): {publicar:?}"
    );
}

#[test]
fn release_publishes_without_waiting_for_macos() {
    let texto = release();
    let publicar = job(&texto, "release");
    assert!(
        publicar
            .iter()
            .any(|l| l.contains("needs:") && l.contains("build-linux")),
        "la release espera a Linux: {publicar:?}"
    );
    assert!(
        publicar
            .iter()
            .any(|l| l.contains("needs:") && l.contains("build-windows")),
        "Windows sigue en las dependencias (opcional, como hoy): {publicar:?}"
    );
    assert!(
        !publicar.iter().any(|l| l.contains("build-macos")),
        "la release ya no espera a build-macos: {publicar:?}"
    );
    assert!(
        !publicar.iter().any(|l| l.contains("relay-macos-universal")),
        "la release ya no publica los assets de macOS: {publicar:?}"
    );
}

#[test]
fn macos_package_is_added_by_a_separate_tag_only_job() {
    let texto = release();
    let agregar = job(&texto, "release-macos");
    assert!(!agregar.is_empty(), "existe el trabajo release-macos");
    assert!(
        agregar.iter().any(|l| {
            l.contains("if:")
                && l.contains("github.event_name == 'push'")
                && l.contains("startsWith(github.ref, 'refs/tags/v')")
        }),
        "el trabajo de macOS solo corre con un tag v* desde push: {agregar:?}"
    );
    assert!(
        agregar
            .iter()
            .any(|l| l.trim() == "needs: [build-macos, release]"),
        "corre solo cuando build-macos y la publicación (release) terminaron: {agregar:?}"
    );
    assert!(
        agregar
            .iter()
            .any(|l| l.contains("softprops/action-gh-release")),
        "agrega los archivos a la versión ya publicada: {agregar:?}"
    );
    for esperado in [
        "dist/relay-macos-universal",
        "dist/relay-macos-universal.sha256",
        "dist/relay-macos-universal.tar.gz",
        "dist/relay-macos-universal.tar.gz.sha256",
    ] {
        assert!(
            agregar.iter().any(|l| l.contains(esperado)),
            "publica {esperado}: {agregar:?}"
        );
    }
}

#[test]
fn version_check_passes_a_manual_rehearsal_without_a_tag() {
    let texto = release();
    let check = job(&texto, "version-check");
    assert!(
        check
            .iter()
            .any(|l| l.contains("github.event_name") && l.contains("workflow_dispatch")),
        "la corrida manual se reconoce: {check:?}"
    );
    assert!(
        check.iter().any(|l| l.contains("Cargo.toml: $version")),
        "muestra la versión de Cargo.toml: {check:?}"
    );
    assert!(
        check
            .iter()
            .any(|l| l.trim() == "if [ \"$tag\" != \"$version\" ]; then"),
        "con tag sigue la comparación estricta: {check:?}"
    );
}

#[test]
fn linux_and_windows_rehearse_installing_the_built_package() {
    let texto = release();
    let linux = job(&texto, "build-linux");
    for esperado in [
        "rehearsal install with the real installer",
        "RELAY_RELEASE_BASE",
        "RELAY_VERSION",
        "sh ./install.sh",
        "bin/relay\" --version",
    ] {
        assert!(
            linux.iter().any(|l| l.contains(esperado)),
            "ensayo en Linux instala con el instalador real ({esperado}): {linux:?}"
        );
    }
    let windows = job(&texto, "build-windows");
    for esperado in [
        "rehearsal install with the real installer",
        "RELAY_RELEASE_BASE",
        "RELAY_VERSION",
        "RELAY_SKIP_PATH_UPDATE",
        "install.ps1",
        "--version",
    ] {
        assert!(
            windows.iter().any(|l| l.contains(esperado)),
            "ensayo en Windows instala con el instalador real ({esperado}): {windows:?}"
        );
    }
}

#[test]
fn ship_docs_name_the_rehearsal_command() {
    let texto = skill();
    assert!(
        texto.contains("gh workflow run release.yml --ref <branch>"),
        "SKILL.md explica el ensayo antes de sacar el tag"
    );
}

/// Each main push tests only its own changes, so a waiting run that a newer
/// push drops leaves them untested: main runs never share a group.
#[test]
fn main_pushes_never_share_a_concurrency_group() {
    let texto = ci();
    let grupo = texto
        .lines()
        .find(|l| l.trim_start().starts_with("group:"))
        .expect("the workflow declares its group");
    assert!(
        grupo.contains("github.ref == 'refs/heads/main' &&") && grupo.contains("github.sha"),
        "one group per main commit: {grupo}"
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
