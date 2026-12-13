//! MAPA-PREPARAR: `relay mapa preparar [proyecto]` runs each
//! `[mapa] preparar` command only while its `listo` path is missing
//! in the project, exits 0 even when the program does not exist
//! (the entry stays `falta: <programa>`), and `relay estado --rol
//! tecnica` shows the `Mapa: <listo> falta` line, with its motive,
//! only for a tool still missing after the last attempt. On main
//! none of this exists, so these fail on the exit/stdout/filesystem
//! assertions, not on an import error.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

fn bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_relay"))
}

/// Temp project with `[mapa] preparar` from `entradas` (TOML inline
/// tables) plus a ready `timeout_s`.
fn proyecto(entradas: &str) -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let wt = dir.path().join("wt");
    let estado = dir.path().join("estado");
    std::fs::create_dir_all(wt.join(".agent-relay")).expect("config dir");
    std::fs::write(
        wt.join(".agent-relay/proyecto.toml"),
        format!("[mapa]\ntimeout_s = 15\npreparar = [{entradas}]\n"),
    )
    .expect("config");
    (dir, wt, estado)
}

fn preparar(wt: &Path, estado: &Path) -> (i32, String) {
    let out = Command::new(bin())
        .args(["mapa", "preparar", &wt.to_string_lossy()])
        .current_dir(wt)
        .env("AGENT_RELAY_MAPA_DIR", estado)
        .output()
        .expect("relay runs");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).to_string(),
    )
}

fn estado_tecnica(wt: &Path, estado: &Path) -> (i32, String) {
    let out = Command::new(bin())
        .args(["estado", &wt.to_string_lossy(), "--rol", "tecnica"])
        .current_dir(wt)
        .env("AGENT_RELAY_MAPA_DIR", estado)
        .output()
        .expect("relay runs");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).to_string(),
    )
}

#[cfg(unix)]
fn chmod_x(ruta: &Path) {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(ruta, std::fs::Permissions::from_mode(0o755)).expect("chmod");
}

#[test]
fn falta_runs_the_command_once_and_the_second_time_skips_it() {
    #[cfg(unix)]
    {
        let (_dir, wt, estado) = proyecto("{ listo = \"listo.txt\", comando = \"./crear.sh\" }");
        std::fs::write(
            wt.join("crear.sh"),
            "#!/bin/sh\necho x >> contador.txt\ntouch listo.txt\n",
        )
        .expect("script");
        chmod_x(&wt.join("crear.sh"));

        let (code, out) = preparar(&wt, &estado);
        assert_eq!(code, 0, "first preparar exits 0: {out}");
        assert!(
            wt.join("listo.txt").exists(),
            "the command created listo: {out}"
        );
        let contador = std::fs::read_to_string(wt.join("contador.txt")).expect("counter");
        assert_eq!(contador.lines().count(), 1, "ran once: {contador}");

        let (code, out) = preparar(&wt, &estado);
        assert_eq!(code, 0, "second preparar exits 0: {out}");
        let contador = std::fs::read_to_string(wt.join("contador.txt")).expect("counter");
        assert_eq!(contador.lines().count(), 1, "second run skips: {contador}");
    }
}

#[test]
fn a_missing_program_stays_falta_exits_zero_and_estado_shows_it() {
    let (_dir, wt, estado) =
        proyecto("{ listo = \"nope.txt\", comando = \"programa-que-no-existe-xyz --init\" }");

    // Before any attempt estado shows no Mapa line.
    let (code, out) = estado_tecnica(&wt, &estado);
    assert_eq!(code, 0, "estado exits 0: {out}");
    assert!(!out.contains("Mapa:"), "no attempt yet, no line: {out}");

    let (code, out) = preparar(&wt, &estado);
    assert_eq!(code, 0, "missing program still exits 0: {out}");
    assert!(!wt.join("nope.txt").exists(), "nothing was created: {out}");
    assert!(
        out.contains("falta: programa-que-no-existe-xyz"),
        "the attempt line names the missing program: {out}"
    );

    let (code, out) = estado_tecnica(&wt, &estado);
    assert_eq!(code, 0, "estado exits 0: {out}");
    assert!(
        out.contains("Mapa: nope.txt falta") && out.contains("falta: programa-que-no-existe-xyz"),
        "estado shows the missing tool with its motive: {out}"
    );

    // Once listo exists the line goes away.
    std::fs::write(wt.join("nope.txt"), "").expect("listo");
    let (code, out) = estado_tecnica(&wt, &estado);
    assert_eq!(code, 0, "estado exits 0: {out}");
    assert!(!out.contains("Mapa:"), "ready tools print no line: {out}");
}

#[test]
fn a_failing_command_records_its_rc_in_estado() {
    let (_dir, wt, estado) = proyecto("{ listo = \"rc.txt\", comando = \"sh -c 'exit 3'\" }");

    let (code, out) = preparar(&wt, &estado);
    assert_eq!(code, 0, "a failing command still exits 0: {out}");
    assert!(!wt.join("rc.txt").exists());

    let (code, out) = estado_tecnica(&wt, &estado);
    assert_eq!(code, 0, "estado exits 0: {out}");
    assert!(
        out.contains("Mapa: rc.txt falta") && out.contains("rc 3"),
        "estado records rc 3: {out}"
    );
}
