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
    // CI-WINDOWS-EN-PARTES: the unpartitioned job now runs only the daily,
    // manual and release-tag events; PRs and main pushes run the three
    // partitioned jobs (covered by the test below).
    assert!(
        suite.iter().any(|l| {
            l.trim_start().starts_with("if:")
                && l.contains("github.event_name == 'schedule'")
                && l.contains("github.event_name == 'workflow_dispatch'")
                && l.contains("github.ref_type == 'tag'")
        }),
        "el job sin particionar solo corre en diaria, manual y tags: {suite:?}"
    );
}

/// CI-WINDOWS-EN-PARTES: on PRs and main pushes the Windows selection runs
/// split in three `windows-latest` jobs (`--partition count:n/3`), each
/// building the whole workspace, behind a final job named exactly
/// `suite (windows-latest)` (the name `[merge_ci]` requires). The final
/// job depends on all three parts, runs with `always()` and is green only
/// when every part succeeded; an empty selection skips the test step in
/// each part, so the parts (and the final check) stay green. Each part
/// uploads its JUnit report under a distinct name.
#[test]
fn windows_pr_and_main_suite_is_split_in_three_partitions_behind_the_final_check() {
    let texto = ci();
    // nextest format is count:M/N: M is the part, N the total. The
    // declared partitions cover the total exactly: 1/3, 2/3 and 3/3.
    let mut partes: Vec<(u32, u32)> = Vec::new();
    for resto in texto.split("--partition count:").skip(1) {
        let parte: String = resto.chars().take_while(|c| c.is_ascii_digit()).collect();
        let total: String = resto
            .split_once('/')
            .map(|(_, resto)| resto.chars().take_while(|c| c.is_ascii_digit()).collect())
            .unwrap_or_default();
        let parte: u32 = parte.parse().expect("número de la partición");
        let total: u32 = total.parse().expect("total de la partición");
        assert!(
            parte >= 1 && parte <= total,
            "la parte {parte} no supera el total {total}"
        );
        partes.push((parte, total));
    }
    partes.sort_unstable();
    assert_eq!(
        partes,
        vec![(1, 3), (2, 3), (3, 3)],
        "las tres particiones cubren el total declarado"
    );
    let mut junit = Vec::new();
    for n in 1..=3 {
        let bloque = job(&texto, &format!("suite-windows-{n}"));
        assert!(!bloque.is_empty(), "existe el trabajo suite-windows-{n}");
        for esperado in [
            "windows-latest".to_string(),
            "cargo nextest run --workspace --profile ci --no-run".to_string(),
            "scripts/ci-seleccion.sh".to_string(),
            format!("--partition count:{n}/3"),
            "steps.sel.outputs.args != ''".to_string(),
            format!("junit-rust-windows-part-{n}"),
        ] {
            assert!(
                bloque.iter().any(|l| l.contains(&esperado)),
                "la parte {n} contiene {esperado}: {bloque:?}"
            );
        }
        assert!(
            bloque.iter().any(|l| {
                l.trim_start().starts_with("if:")
                    && l.contains("github.event_name == 'pull_request'")
                    && l.contains("github.ref_type == 'branch'")
            }),
            "la parte {n} solo corre en PRs y pushes a main: {bloque:?}"
        );
        junit.push(
            bloque
                .iter()
                .find(|l| l.contains("junit-rust-windows-part-"))
                .expect("nombre del reporte JUnit de la parte")
                .trim()
                .to_string(),
        );
    }
    junit.sort_unstable();
    junit.dedup();
    assert_eq!(junit.len(), 3, "cada parte sube su JUnit con nombre propio");
    let final_check = job(&texto, "suite-windows");
    let final_texto = final_check.join("\n");
    assert!(
        final_check
            .iter()
            .any(|l| l.trim() == "name: suite (windows-latest)"),
        "el chequeo final se llama como exige [merge_ci]: {final_check:?}"
    );
    assert!(
        final_check
            .iter()
            .any(|l| { l.trim_start().starts_with("if:") && l.contains("always()") }),
        "el chequeo final corre siempre: {final_check:?}"
    );
    for n in 1..=3 {
        assert!(
            final_texto.contains(&format!("suite-windows-{n}"))
                && final_texto.contains(&format!("needs.suite-windows-{n}.result")),
            "el chequeo final depende de y revisa la parte {n}: {final_texto}"
        );
    }
    assert_eq!(
        final_texto.matches("== \"success\"").count(),
        3,
        "solo las tres partes en success dejan el chequeo final en verde: {final_texto}"
    );
    assert!(
        final_texto.contains("exit 1"),
        "una parte fallida, cancelada u omitida deja el chequeo final en rojo: {final_texto}"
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

/// `latest` is what `relay update` and the installers read: a version gets
/// there only after its macOS package is uploaded.
#[test]
fn release_becomes_latest_only_after_the_macos_package() {
    let texto = release();
    let publish = job(&texto, "release");
    let add_macos = job(&texto, "release-macos");
    for (name, block) in [("release", &publish), ("release-macos", &add_macos)] {
        let uploads = block
            .iter()
            .filter(|l| l.contains("softprops/action-gh-release"))
            .count();
        let hidden = block
            .iter()
            .filter(|l| l.trim() == "prerelease: true")
            .count();
        assert!(uploads > 0, "{name} uploads files: {block:?}");
        assert_eq!(
            uploads, hidden,
            "every upload in {name} keeps the version a prerelease: {block:?}"
        );
    }
    let promotions = texto
        .lines()
        .filter(|l| l.contains("--prerelease=false --latest"))
        .count();
    assert_eq!(promotions, 1, "the version is promoted in one place");
    let position = |needle: &str| add_macos.iter().position(|l| l.contains(needle));
    let upload = position("dist/relay-macos-universal.tar.gz.sha256");
    let promote = position("--prerelease=false --latest");
    assert!(
        upload.is_some() && upload < promote,
        "promoted after the macOS files are uploaded: {add_macos:?}"
    );
    assert!(
        position("fail_on_unmatched_files: true").is_some(),
        "a missing macOS file stops the promotion: {add_macos:?}"
    );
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
