//! INSTALAR-UN-COMANDO point 8 (second half): the release package built
//! from this repo, extracted somewhere else, carries everything
//! `bin/relay install` and the plugins need — the extracted binary
//! installs a fresh project and `--check` verifies the entries.
//! Fails if the package ever loses a file `install` reads at runtime.
//!
//! The build requires a clean tracked tree (`build::prepara`). To keep
//! that from turning a developer's uncommitted changes into a false
//! red, the package is built from a temporary clone of `HEAD` of this
//! checkout, never from the working tree itself.

#![allow(clippy::expect_used)]

use relay_dist::paquete;
use relay_git::GitCli;
use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(unix)]
#[test]
fn el_paquete_de_este_repo_instala_y_verifica() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let binario = PathBuf::from(relay_core::testkit::bin::relay!().get_program());
    let tmp = tempfile::tempdir().expect("tempdir");
    let salida = tmp.path().join("salida");

    let clon = tmp.path().join("clon");
    let clonado = Command::new("git")
        .arg("clone")
        .arg(&repo)
        .arg(&clon)
        .output()
        .expect("git clone");
    assert!(
        clonado.status.success(),
        "clone HEAD for the package: {}",
        String::from_utf8_lossy(&clonado.stderr)
    );

    let hecho = paquete::construye(&GitCli, &clon, &binario, "linux-x86_64", &salida)
        .expect("package builds from a clone of HEAD");

    let extraido = tmp.path().join("extraido");
    std::fs::create_dir_all(&extraido).expect("extract dir");
    let tar = Command::new("tar")
        .args(["-xzpf"])
        .arg(&hecho.paquete)
        .arg("-C")
        .arg(&extraido)
        .status()
        .expect("tar");
    assert!(tar.success(), "package extracts");

    let relay = extraido.join("bin/relay");
    assert!(relay.is_file(), "bin/relay travels in the package");
    assert!(extraido.join("SKILL.md").is_file(), "SKILL.md travels");
    let adapters = extraido.join("adapters");
    assert!(adapters.is_dir(), "adapters travel in the package");
    assert!(
        std::fs::read_dir(&adapters)
            .expect("package adapters listing")
            .next()
            .is_some(),
        "the package adapters are not empty"
    );

    let home = tmp.path().join("home");
    let proyecto = tmp.path().join("proyecto");
    std::fs::create_dir_all(&home).expect("home");
    std::fs::create_dir_all(&proyecto).expect("proyecto");
    let proyecto_arg = proyecto.to_string_lossy().into_owned();

    // No `--adapters-dir`: the extracted binary must find the adapters
    // that travelled in its own package, so a package that lost them
    // fails here instead of verifying an empty set of entries.
    let correr = |extra: &[&str]| {
        let mut cmd = Command::new(&relay);
        cmd.arg("install")
            .arg(&proyecto_arg)
            .args(extra)
            .current_dir(&extraido)
            .env("HOME", &home);
        let out = cmd.output().expect("run extracted relay");
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };

    let (code, out, err) = correr(&[]);
    assert_eq!(code, 0, "install from extracted package: {out} {err}");
    assert!(out.contains("instaladas"), "{out}");

    let (code, out, err) = correr(&["--check"]);
    assert_eq!(code, 0, "--check from extracted package: {out} {err}");
    assert!(out.contains("verificadas"), "{out}");
}
