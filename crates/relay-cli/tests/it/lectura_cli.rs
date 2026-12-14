//! LECTURA-ACOTADA: `relay lectura decidir` answers the nucleus verdict
//! for one read. A whole-file read over `[lectura] max_sin_rango` (300 by
//! default) prints the `bloqueado:` line; the same range reread unmodified
//! prints it too; a ranged read, a post-edit reread, and a missing file
//! print nothing. Every case exits 0 (fail-open: the hook blocks only on
//! a `bloqueado:` line).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

fn proyecto(con_config: bool) -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let wt = dir.path().join("wt");
    let estado = dir.path().join("estado");
    std::fs::create_dir_all(wt.join(".agent-relay")).expect("config dir");
    if con_config {
        std::fs::write(
            wt.join(".agent-relay/proyecto.toml"),
            "[lectura]\nmax_sin_rango = 10\n",
        )
        .expect("config");
    }
    (dir, wt, estado)
}

fn archivo(wt: &Path, lineas: usize) -> PathBuf {
    let ruta = wt.join("grande.txt");
    let texto = (0..lineas)
        .map(|i| format!("linea {i}"))
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    std::fs::write(&ruta, texto).expect("fixture");
    ruta
}

fn decidir(wt: &Path, estado: &Path, sesion: &str, ruta: &Path, rango: &[&str]) -> (i32, String) {
    let mut args = vec![
        "lectura".to_string(),
        "decidir".to_string(),
        "--sesion".to_string(),
        sesion.to_string(),
        "--archivo".to_string(),
        ruta.to_string_lossy().into_owned(),
    ];
    args.extend(rango.iter().map(|s| s.to_string()));
    let out = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_relay")))
        .args(&args)
        .current_dir(wt)
        .env("AGENT_RELAY_LECTURA_DIR", estado)
        .output()
        .expect("relay runs");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).to_string(),
    )
}

#[test]
fn whole_file_read_over_the_cap_is_rejected_ranged_passes_reread_rejected_edit_passes() {
    let (_dir, wt, estado) = proyecto(false);
    let ruta = archivo(&wt, 301);

    let (code, out) = decidir(&wt, &estado, "ses-1", &ruta, &[]);
    assert_eq!(code, 0);
    assert!(
        out.contains("bloqueado: lectura-acotada") && out.contains("usa grep -n"),
        "whole-file read of 301 lines is rejected with the hint: {out}"
    );

    let (code, out) = decidir(
        &wt,
        &estado,
        "ses-1",
        &ruta,
        &["--offset", "0", "--limit", "50"],
    );
    assert_eq!(code, 0);
    assert_eq!(out, "", "ranged read passes: {out}");

    let (code, out) = decidir(
        &wt,
        &estado,
        "ses-1",
        &ruta,
        &["--offset", "0", "--limit", "50"],
    );
    assert_eq!(code, 0);
    assert!(
        out.contains("bloqueado: lectura-repetida") && out.contains("ya está en tu contexto"),
        "same-range reread is rejected: {out}"
    );

    let mut contenido = std::fs::read(&ruta).expect("read");
    contenido.extend_from_slice(b"otra\n");
    std::fs::write(&ruta, contenido).expect("edit");
    let (code, out) = decidir(
        &wt,
        &estado,
        "ses-1",
        &ruta,
        &["--offset", "0", "--limit", "50"],
    );
    assert_eq!(code, 0);
    assert_eq!(out, "", "reread after an edit passes: {out}");
}

#[test]
fn missing_file_and_short_file_print_nothing() {
    let (_dir, wt, estado) = proyecto(false);
    let (code, out) = decidir(&wt, &estado, "ses-2", &wt.join("no-existe.txt"), &[]);
    assert_eq!(code, 0);
    assert_eq!(out, "", "missing file fails open: {out}");

    let corta = archivo(&wt, 10);
    let (code, out) = decidir(&wt, &estado, "ses-2", &corta, &[]);
    assert_eq!(code, 0);
    assert_eq!(out, "", "whole-file read within the cap passes: {out}");
}

#[test]
fn project_config_overrides_the_nucleus_default() {
    let (_dir, wt, estado) = proyecto(true);
    let ruta = archivo(&wt, 20);
    let (code, out) = decidir(&wt, &estado, "ses-3", &ruta, &[]);
    assert_eq!(code, 0);
    assert!(
        out.contains("bloqueado: lectura-acotada"),
        "max_sin_rango = 10 rejects a 20-line whole read: {out}"
    );
}
