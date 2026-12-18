//! RUST-93B2-HOJAS: paridad del IO de `messaging.resuelto` sobre fixtures.
//!
//! El mismo escenario que `hojas_paridad.json`: `gh` falso por estado de PR,
//! repo git con `origin/main`, STATUS con un ticket cerrado y uno abierto.
//! Cada expectativa es la salida exacta del Python capturada antes de borrarlo.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_avisos::resuelto::evidencia_ticket as pura_ticket;
use relay_avisos::resuelto::Evidencia;
use relay_engine::resuelto_io;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

static PATH_CANDADO: Mutex<()> = Mutex::new(());

fn escribir(ruta: &Path, texto: &str) {
    std::fs::create_dir_all(ruta.parent().unwrap()).unwrap();
    std::fs::write(ruta, texto).unwrap();
}

fn git(repo: &Path, args: &[&str]) {
    let salida = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .unwrap();
    assert!(
        salida.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&salida.stderr)
    );
}

/// Fixture: `gh` falso, repo `r` hermano del padre del root, STATUS y `root`.
fn fixture() -> (
    tempfile::TempDir,
    std::path::PathBuf,
    std::path::PathBuf,
    String,
) {
    let dir = tempfile::Builder::new()
        .prefix("hojas-resuelto-")
        .tempdir()
        .unwrap();
    let base = dir.path();
    let bin = base.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    // `gh` falso: estado por número de PR, como en la captura del Python.
    escribir(
        &bin.join("gh"),
        "#!/bin/sh\nif echo \"$*\" | grep -q \" 5 \"; then echo '{\"state\":\"MERGED\"}';\n\
         elif echo \"$*\" | grep -q \" 6 \"; then echo '{\"state\":\"OPEN\"}';\n\
         else echo '{\"state\":\"CLOSED\"}'; fi\n",
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permisos = std::fs::metadata(bin.join("gh")).unwrap().permissions();
        permisos.set_mode(0o755);
        std::fs::set_permissions(bin.join("gh"), permisos).unwrap();
    }
    let gest = base.join("g-status");
    let repo = gest.join("r");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["config", "user.email", "t@t"]);
    git(&repo, &["config", "user.name", "t"]);
    escribir(&repo.join("f"), "x");
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "uno"]);
    let sha = String::from_utf8(
        std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .trim()
    .to_string();
    git(&repo, &["update-ref", "refs/remotes/origin/main", &sha]);
    // STATUS en un subdir de la gestión, como lo escanea `_estado_ticket`.
    let root = gest.join("inbox");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(gest.join("sub")).unwrap();
    escribir(
        &gest.join("sub").join("STATUS.md"),
        "| ABC-123 | x | closed hecho |\n| ABC-9 | x | open noted |\n",
    );
    (dir, root, repo, sha)
}

/// `hecho_resuelto` sobre PRs: merged cierra, open sin sha sigue vigente.
#[test]
fn paridad_pr_mergeada_y_abierta() {
    let _candado = PATH_CANDADO.lock().unwrap();
    let (dir, root, _repo, _sha) = fixture();
    let path = format!(
        "{}:{}",
        dir.path().join("bin").display(),
        std::env::var("PATH").unwrap_or_default()
    );
    std::env::set_var("PATH", &path);
    let mut memo = HashMap::new();
    assert_eq!(
        resuelto_io::evidencia_pr("o/r", 5, None, &root, true, &mut memo),
        Some(Evidencia("PR o/r#5 merged".to_string())),
        "PR mergeada cierra como el Python"
    );
    assert_eq!(
        memo.get(&("o/r".to_string(), 5)).map(String::as_str),
        Some("merged")
    );
    assert_eq!(
        resuelto_io::evidencia_pr("r", 6, None, &root, true, &mut memo),
        None,
        "PR abierta sin sha sigue vigente"
    );
}

/// `hecho_resuelto` sobre sha: ancestro de `origin/main` cierra con la receta.
#[test]
fn paridad_sha_ancestro() {
    let _candado = PATH_CANDADO.lock().unwrap();
    let (dir, root, repo, sha) = fixture();
    let path = format!(
        "{}:{}",
        dir.path().join("bin").display(),
        std::env::var("PATH").unwrap_or_default()
    );
    std::env::set_var("PATH", &path);
    let mut memo = HashMap::new();
    let evidencia =
        resuelto_io::evidencia_pr("o/r", 6, Some(&sha), &root, true, &mut memo).unwrap();
    assert_eq!(evidencia.0, format!("sha {sha} en origin/main de o/r"));
    // Sin repo, el root manda: fuera de un checkout no hay ancestro (paridad:
    // el Python devolvía None sobre la fixture).
    assert_eq!(
        resuelto_io::evidencia_pr("", 0, Some(&sha), &root, true, &mut memo),
        None
    );
    // Dentro del checkout sí: la receta nombra el camino real.
    assert_eq!(
        resuelto_io::evidencia_pr("", 0, Some(&sha), &repo, true, &mut memo)
            .unwrap()
            .0,
        format!("sha {sha} en origin/main de {}", repo.display())
    );
    assert_eq!(
        resuelto_io::evidencia_pr("o/r", 6, Some("deadbee1234"), &root, true, &mut memo),
        None,
        "sha falso no es ancestro"
    );
}

/// `hecho_resuelto` sobre tickets del STATUS: cerrado cierra, abierto no.
#[test]
fn paridad_ticket_del_status() {
    let (_dir, root, _repo, _sha) = fixture();
    assert_eq!(
        resuelto_io::evidencia_ticket_en_raiz("ABC-123", &root),
        pura_ticket("ABC-123", "closed"),
    );
    assert_eq!(resuelto_io::evidencia_ticket_en_raiz("ABC-9", &root), None);
    assert_eq!(
        resuelto_io::evidencia_ticket_en_raiz("ABC-404", &root),
        None
    );
}
