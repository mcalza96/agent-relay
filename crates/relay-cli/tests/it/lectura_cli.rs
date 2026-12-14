//! LECTURA-ACOTADA: `relay lectura decidir` rejects a whole-file read of a
//! file longer than `[lectura] max_sin_rango`, lets a ranged read pass,
//! rejects a same-range reread of an untouched file, and lets the reread
//! pass after an edit. Missing files and bad usage fail open (empty, 0).
//! On main the subcommand does not exist, so these fail on the
//! exit/stdout assertions, not on an import error.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

fn proyecto() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let wt = dir.path().join("wt");
    let estado = dir.path().join("estado");
    std::fs::create_dir_all(wt.join(".agent-relay")).expect("config dir");
    std::fs::write(
        wt.join(".agent-relay/proyecto.toml"),
        "[lectura]\nmax_sin_rango = 300\n",
    )
    .expect("config");
    (dir, wt, estado)
}

fn decidir(wt: &Path, estado: &Path, args: &[&str]) -> (i32, String) {
    let out = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_relay")))
        .arg("lectura")
        .arg("decidir")
        .args(args)
        .current_dir(wt)
        .env("AGENT_RELAY_LECTURA_DIR", estado)
        .output()
        .expect("relay runs");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).to_string(),
    )
}

/// A file with exactly `n` lines.
fn archivo(wt: &Path, nombre: &str, n: usize) -> PathBuf {
    let ruta = wt.join(nombre);
    let mut texto = String::new();
    for i in 0..n {
        texto.push_str(&format!("line {i}\n"));
    }
    std::fs::write(&ruta, texto).expect("write file");
    ruta
}

#[test]
fn whole_file_read_of_301_lines_is_rejected_and_ranged_passes() {
    let (_dir, wt, estado) = proyecto();
    let ruta = archivo(&wt, "big.rs", 301);
    let nombre = ruta.to_string_lossy().into_owned();
    let (code, out) = decidir(&wt, &estado, &["--sesion", "s1", "--archivo", &nombre]);
    assert_eq!(code, 0);
    assert!(
        out.starts_with("bloqueado: lectura-acotada")
            && out.contains("usa grep -n / mcview / codegraph y lee con offset+limit"),
        "{out}"
    );
    let (code, out) = decidir(
        &wt,
        &estado,
        &[
            "--sesion",
            "s2",
            "--archivo",
            &nombre,
            "--offset",
            "0",
            "--limit",
            "50",
        ],
    );
    assert_eq!(code, 0, "a ranged read passes: {out}");
    assert_eq!(out, "", "an allow prints nothing: {out}");
}

#[test]
fn unreadable_config_falls_back_to_the_nucleus_default() {
    let (_dir, wt, estado) = proyecto();
    std::fs::remove_file(wt.join(".agent-relay/proyecto.toml")).expect("remove config");
    let ruta = archivo(&wt, "big.rs", 301);
    let nombre = ruta.to_string_lossy().into_owned();
    let (code, out) = decidir(&wt, &estado, &["--sesion", "s1", "--archivo", &nombre]);
    assert_eq!(code, 0);
    assert!(out.starts_with("bloqueado: lectura-acotada"), "{out}");
}

#[test]
fn same_range_reread_is_rejected_until_an_edit() {
    let (_dir, wt, estado) = proyecto();
    let ruta = archivo(&wt, "big.rs", 5000);
    let nombre = ruta.to_string_lossy().into_owned();
    let args = [
        "--sesion",
        "s1",
        "--archivo",
        &nombre,
        "--offset",
        "0",
        "--limit",
        "50",
    ];
    let (code, first) = decidir(&wt, &estado, &args);
    assert_eq!((code, first.as_str()), (0, ""), "first read passes");
    let (code, out) = decidir(&wt, &estado, &args);
    assert_eq!(code, 0);
    assert!(
        out.starts_with("bloqueado: lectura-repetida") && out.contains("ya está en tu contexto"),
        "{out}"
    );
    std::fs::write(&ruta, "edited\n").expect("edit the file");
    let (code, out) = decidir(&wt, &estado, &args);
    assert_eq!(code, 0, "reread after an edit passes: {out}");
    assert_eq!(out, "", "an allow prints nothing: {out}");
}

#[test]
fn missing_file_and_bad_usage_fail_open() {
    let (_dir, wt, estado) = proyecto();
    let (code, out) = decidir(
        &wt,
        &estado,
        &["--sesion", "s1", "--archivo", "no-existe.rs"],
    );
    assert_eq!((code, out.as_str()), (0, ""));
    let (code, out) = decidir(&wt, &estado, &["--sesion", "s1"]);
    assert_eq!((code, out.as_str()), (0, ""));
}
