//! AYUDA-UN-SOLO-TEXTO: every command with its own usage text answers
//! `--help` with that same text on stdout (exit 0), and its misuse error
//! (stderr, exit 2) carries the same text. One text per command/action,
//! read by both paths.

#![allow(clippy::expect_used)]
#![allow(clippy::unwrap_used)]

use std::path::Path;

/// Hermetic env, like `baseline`: a blank HOME with no skill (the
/// freshness gate passes through), no session, far from any checkout.
fn corre(args: &[&str], tmp: &Path) -> (i32, String, String) {
    let mut cmd = relay_core::testkit::bin::relay!();
    cmd.args(args);
    cmd.current_dir(tmp);
    cmd.env_clear();
    cmd.env(
        "PATH",
        std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".to_string()),
    );
    cmd.env("HOME", tmp.to_string_lossy().into_owned());
    cmd.env(
        "AGENT_RELAY_DIR",
        tmp.join("relay-dir").to_string_lossy().into_owned(),
    );
    cmd.env(
        "AGENT_RELAY_SKILL",
        tmp.join("skill").to_string_lossy().into_owned(),
    );
    cmd.env("RELAY_REPO", "/inexistente");
    let salida = cmd.output().expect("el binario relay corre");
    (
        salida.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&salida.stdout).into_owned(),
        String::from_utf8_lossy(&salida.stderr).into_owned(),
    )
}

/// `--help` on stdout with exit 0, and the misuse error on stderr with
/// exit 2 carrying the very same text.
fn mismo_texto(help: &[&str], mal_uso: &[&str], tmp: &Path) {
    let (codigo, salida, error) = corre(help, tmp);
    assert_eq!(codigo, 0, "{help:?} {salida}{error}");
    assert_eq!(error, "", "{help:?} {error}");
    let texto = salida.trim();
    assert!(!texto.is_empty(), "{help:?} sin texto");
    let (codigo, _, error) = corre(mal_uso, tmp);
    assert_eq!(codigo, 2, "{mal_uso:?} {error}");
    assert!(
        error.contains(texto),
        "{mal_uso:?}: el mal uso no lleva el texto de --help\n{error}\n---\n{texto}"
    );
}

#[test]
fn los_comandos_con_texto_propio_responden_lo_mismo_en_ayuda_y_en_mal_uso() {
    let tmp = tempfile::tempdir().expect("tempdir");
    mismo_texto(&["trinquete", "--help"], &["trinquete"], tmp.path());
    mismo_texto(&["panel", "--help"], &["panel", "--bogus"], tmp.path());
    mismo_texto(&["dist", "--help"], &["dist", "bogus"], tmp.path());
    for accion in [
        "aprobar",
        "cerrar",
        "cerrar_tras_merge",
        "descartar",
        "detener",
        "entregar",
        "mergear",
        "registrar-pr",
        "registrar-preview",
        "retener",
        "retirar_restos",
        "retirar_ticket",
        "reubicar",
        "revisar",
        "soltar",
    ] {
        mismo_texto(
            &["dev_worktree", accion, "--help"],
            &["dev_worktree", accion],
            tmp.path(),
        );
    }
}

#[test]
fn los_alias_de_dist_muestran_su_sintaxis() {
    let tmp = tempfile::tempdir().expect("tempdir");
    for (alias, sintaxis) in [
        (
            "publicar",
            "usage: relay publicar [--repo DIR] [--salida DIR] [--releases R] [--gh G] [--notas N]",
        ),
        (
            "update",
            "usage: relay update [--destino RUTA] [--releases R] [--gh G] [--token-env V] [--rollback]",
        ),
        ("install", "usage: relay install [PROJECT]"),
        ("build", "usage: relay build [--repo DIR] [--salida DIR] [--binario BIN] [--plataforma NAME]"),
        (
            "trinquete",
            "relay trinquete suite --junit <report> <list>",
        ),
        (
            "panel",
            "usage: relay panel [--cada S] [--json] [--una-vez] [--refrescos N] [--foto]",
        ),
    ] {
        let (codigo, salida, error) = corre(&[alias, "--help"], tmp.path());
        assert_eq!(codigo, 0, "{alias} {salida}{error}");
        assert_eq!(error, "", "{alias} {error}");
        assert!(salida.contains(sintaxis), "{alias}: {salida}");
    }
}
