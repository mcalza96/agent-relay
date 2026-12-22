//! INSTALAR-UN-COMANDO point 8 (second half): the release package built
//! from this repo, extracted somewhere else, carries everything
//! `bin/relay install` and the plugins need — the extracted binary
//! installs a fresh project and `--check` verifies the entries.
//! Fails if the package ever loses a file `install` reads at runtime.
//!
//! The build requires a clean tracked tree (`build::prepara`), which
//! the gate provides.

#![allow(clippy::expect_used)]

use relay_dist::paquete;
use relay_git::GitCli;
use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(unix)]
#[test]
fn el_paquete_de_este_repo_instala_y_verifica() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let binario = relay_core::testkit::bin::relay!()
        .get_program()
        .to_path_buf();
    let tmp = tempfile::tempdir().expect("tempdir");
    let salida = tmp.path().join("salida");

    let hecho = paquete::construye(&GitCli, &repo, &binario, "linux-x86_64", &salida)
        .expect("package builds from this repo");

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

    let home = tmp.path().join("home");
    let proyecto = tmp.path().join("proyecto");
    std::fs::create_dir_all(&home).expect("home");
    std::fs::create_dir_all(&proyecto).expect("proyecto");
    let adapters = tmp.path().join("adapters-vacia");
    let proyecto_arg = proyecto.to_string_lossy().into_owned();
    let adapters_arg = adapters.to_string_lossy().into_owned();

    let correr = |extra: &[&str]| {
        let mut cmd = Command::new(&relay);
        cmd.arg("install")
            .arg(&proyecto_arg)
            .args(extra)
            .arg("--adapters-dir")
            .arg(&adapters_arg)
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
