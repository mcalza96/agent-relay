//! RUST-94-CORTE-FINAL: port of `test_cli_baseline.py` (C5).
//!
//! The Python suite is gone with the cut, so this pins the native contract
//! instead: every name from the old baseline still resolves, the removed
//! Python-only names answer the native clap error (never Python), and the
//! surface stays English-only.
//!
//! `motor` is out of the codes map on purpose: `motor --help` runs the
//! daemon loop instead of answering (pre-existing RUST-50 gap, noted in the
//! R1 report). Its discovery is still pinned by the `--help` listing test.

#![allow(clippy::expect_used)]
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

fn binario() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_relay"))
}

/// Hermetic env, like the Python baseline's isolated one: a blank HOME with
/// no skill (the freshness gate passes through), no session, far from any
/// checkout. Nothing may depend on the machine running the test.
fn entorno(tmp: &Path) -> Vec<(String, String)> {
    let path = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".to_string());
    vec![
        ("PATH".to_string(), path),
        ("HOME".to_string(), tmp.to_string_lossy().into_owned()),
        (
            "SCRUM_SKILL".to_string(),
            tmp.join("skill").to_string_lossy().into_owned(),
        ),
        ("RELAY_REPO".to_string(), "/inexistente".to_string()),
    ]
}

fn corre(nombre: &str, args: &[&str], tmp: &Path) -> (i32, String, String) {
    let mut cmd = Command::new(binario());
    cmd.arg(nombre);
    cmd.args(args);
    cmd.current_dir(tmp);
    cmd.env_clear();
    for (k, v) in entorno(tmp) {
        cmd.env(k, v);
    }
    let salida = cmd.output().expect("el binario relay corre");
    (
        salida.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&salida.stdout).into_owned(),
        String::from_utf8_lossy(&salida.stderr).into_owned(),
    )
}

/// Every name the Python baseline knew, minus `motor` (see module docs).
fn comandos() -> Vec<&'static str> {
    vec![
        "archivar",
        "away",
        "barrido",
        "barrido_maquina",
        "build",
        "check_report",
        "costo_fondo",
        "despertar",
        "despliegue",
        "dev_worktree",
        "estado",
        "focus",
        "frontera",
        "fusionar-registro",
        "gate_cola",
        "generar",
        "harness",
        "inbox",
        "install",
        "lanzar",
        "medir",
        "panel",
        "pendientes",
        "proyectos",
        "publicar",
        "quien",
        "roles",
        "skill_al_dia",
        "stale_worktrees",
        "status",
        "trinquete",
        "update",
        "verificar",
        "wake",
    ]
}

#[test]
fn codigos_de_help_no_cambian() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut mapa: BTreeMap<String, i32> = BTreeMap::new();
    for comando in comandos() {
        let (codigo, _, _) = corre(comando, &["--help"], tmp.path());
        mapa.insert(comando.to_string(), codigo);
    }
    let texto = mapa
        .iter()
        .map(|(c, n)| format!("{c} {n}"))
        .collect::<Vec<_>>()
        .join("\n");
    insta::assert_snapshot!(texto, @"
    archivar 2
    away 2
    barrido 2
    barrido_maquina 2
    build 0
    check_report 2
    costo_fondo 2
    despertar 2
    despliegue 2
    dev_worktree 2
    estado 2
    focus 2
    frontera 2
    fusionar-registro 2
    gate_cola 2
    generar 2
    harness 2
    inbox 0
    install 2
    lanzar 2
    medir 2
    panel 2
    pendientes 2
    proyectos 2
    publicar 0
    quien 2
    roles 2
    skill_al_dia 0
    stale_worktrees 0
    status 2
    trinquete 0
    update 0
    verificar 2
    wake 0
    ");
}

#[test]
fn desconocidos_nunca_delegan_a_python() {
    let tmp = tempfile::tempdir().expect("tempdir");
    for comando in [
        "barrido",
        "barrido_maquina",
        "estado",
        "frontera",
        "gate_cola",
        "harness",
        "install",
        "proyectos",
        "roles",
    ] {
        let (codigo, _, error) = corre(comando, &["--help"], tmp.path());
        assert_eq!(codigo, 2, "{comando}");
        assert!(
            error.contains("unrecognized subcommand"),
            "{comando}: {error}"
        );
        for resto in ["relay.py", "Traceback", "python3"] {
            assert!(!error.contains(resto), "{comando} delega: {error}");
        }
    }
}

#[test]
fn superficie_en_ingles_y_sin_alias() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut cmd = Command::new(binario());
    cmd.arg("--help");
    cmd.current_dir(tmp.path());
    cmd.env_clear();
    for (k, v) in entorno(tmp.path()) {
        cmd.env(k, v);
    }
    let salida = cmd.output().expect("el binario relay corre");
    assert_eq!(salida.status.code(), Some(0));
    let texto = String::from_utf8_lossy(&salida.stdout).into_owned();
    for nombre in [
        "generar",
        "fusionar-registro",
        "quien",
        "verificar",
        "request",
        "log",
    ] {
        assert!(texto.contains(nombre), "falta {nombre}");
    }
    // RUST-44: no Spanish aliases come back with the cut.
    let (codigo, _, error) = corre("pedido", &[], tmp.path());
    assert_eq!(codigo, 2, "{error}");
    assert!(error.contains("unrecognized subcommand"), "{error}");
}
