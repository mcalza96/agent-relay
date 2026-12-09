//! `relay trinquete` ratchet checks (RUST-DIST-AWAY): `list` only shrinks,
//! `suite` pins the log/JUnit failures to the known list.

#![allow(clippy::expect_used)]

use std::collections::BTreeSet;
use std::path::PathBuf;

use relay_gate::ratchet;

fn escribe(dir: &std::path::Path, nombre: &str, contenido: &str) -> PathBuf {
    let ruta = dir.join(nombre);
    std::fs::write(&ruta, contenido).expect("fixture");
    ruta
}

fn tmp() -> tempfile::TempDir {
    tempfile::tempdir().expect("tempdir")
}

#[test]
fn known_ignora_vacios_y_comentarios() {
    let lista = ratchet::known("# rojos conocidos\n\nalpha\n  beta  \n# otro\n");
    assert_eq!(
        lista,
        BTreeSet::from(["alpha".to_string(), "beta".to_string()])
    );
}

#[test]
fn lista_que_crece_rechaza() {
    let actual = BTreeSet::from(["a".to_string(), "b".to_string()]);
    let padre = BTreeSet::from(["a".to_string()]);
    assert_eq!(
        ratchet::check_list(&actual, &padre),
        Err(vec!["b".to_string()])
    );
}

#[test]
fn lista_que_achica_o_iguala_pasa() {
    let padre = BTreeSet::from(["a".to_string(), "b".to_string()]);
    assert!(ratchet::check_list(&padre, &padre).is_ok());
    assert!(ratchet::check_list(&BTreeSet::from(["a".to_string()]), &padre).is_ok());
}

#[test]
fn suite_fallo_nuevo_rechaza() {
    let fallos = BTreeSet::from(["nuevo".to_string()]);
    let conocidos = BTreeSet::from(["viejo".to_string()]);
    let Err((mensaje, nombres)) = ratchet::check_suite(&fallos, &conocidos) else {
        panic!("debio rechazar");
    };
    assert!(mensaje.contains("new failures"));
    assert_eq!(nombres, vec!["nuevo".to_string()]);
}

#[test]
fn suite_fallo_que_ya_no_falla_rechaza() {
    let fallos = BTreeSet::new();
    let conocidos = BTreeSet::from(["viejo".to_string()]);
    let Err((mensaje, nombres)) = ratchet::check_suite(&fallos, &conocidos) else {
        panic!("debio rechazar");
    };
    assert!(mensaje.contains("no longer failing"));
    assert_eq!(nombres, vec!["viejo".to_string()]);
}

#[test]
fn suite_verde_pasa() {
    let ambos = BTreeSet::from(["rojo".to_string()]);
    assert!(ratchet::check_suite(&ambos, &ambos).is_ok());
    assert!(ratchet::check_suite(&BTreeSet::new(), &BTreeSet::new()).is_ok());
}

const LOG_NODE: &str = "ℹ tests 3\n✔ ok uno (1.2ms)\n✖ falla dos (3.4ms)\n✖ falla tres\n";

#[test]
fn suite_log_por_defecto() {
    let conocidos = BTreeSet::from(["falla dos".to_string(), "falla tres".to_string()]);
    assert!(ratchet::suite_log(
        LOG_NODE,
        &conocidos,
        ratchet::NODE_FAIL,
        ratchet::NODE_SUMMARY
    )
    .is_ok());
    let Err((mensaje, nombres)) = ratchet::suite_log(
        LOG_NODE,
        &BTreeSet::new(),
        ratchet::NODE_FAIL,
        ratchet::NODE_SUMMARY,
    ) else {
        panic!("debio rechazar");
    };
    assert!(mensaje.contains("new failures"));
    assert_eq!(
        nombres,
        vec!["falla dos".to_string(), "falla tres".to_string()]
    );
}

#[test]
fn suite_log_sin_resumen_rechaza() {
    let Err((mensaje, ultimas)) = ratchet::suite_log(
        "✖ falla dos (1ms)\n",
        &BTreeSet::new(),
        ratchet::NODE_FAIL,
        ratchet::NODE_SUMMARY,
    ) else {
        panic!("debio rechazar");
    };
    assert!(mensaje.contains("never reached its summary"));
    assert_eq!(ultimas, vec!["✖ falla dos (1ms)".to_string()]);
}

#[test]
fn failing_ignora_colores_y_el_resto() {
    let log = "\u{1b}[31m✖ con color (2ms)\u{1b}[0m\nfailing tests:\n✖ falla dos\n";
    let fallos = ratchet::failing(log, ratchet::NODE_FAIL).expect("regex");
    assert!(!fallos.contains("failing tests:"));
    let fallos = ratchet::failing(&ratchet::sin_ansi(log), ratchet::NODE_FAIL).expect("regex");
    assert!(fallos.contains("con color"));
}

#[test]
fn suite_otro_runner_con_flags() {
    let log = "FAILED tests/test_x.py::test_roto - assert\n===== 1 failed in 2.33s =====\n";
    let conocidos = BTreeSet::from(["tests/test_x.py::test_roto".to_string()]);
    assert!(ratchet::suite_log(log, &conocidos, r"^FAILED (\S+)", r"^=+ .* in [0-9.]+s",).is_ok());
}

#[test]
fn suite_junit_nuevo_y_fijo() {
    let dir = tmp();
    let reporte = escribe(
        dir.path(),
        "junit.xml",
        r#"<?xml version="1.0"?><testsuite tests="2" failures="1" errors="0" skipped="0"><testcase classname="suite" name="roto" time="0.1"><failure message="x"/></testcase><testcase classname="suite" name="ok" time="0.1"/></testsuite>"#,
    );
    let fallos = ratchet::fallos_junit(&reporte).expect("junit");
    assert_eq!(fallos, BTreeSet::from(["suite > roto".to_string()]));
    assert!(ratchet::check_suite(&fallos, &BTreeSet::from(["suite > roto".to_string()])).is_ok());
    let Err((mensaje, _)) =
        ratchet::check_suite(&fallos, &BTreeSet::from(["suite > otro".to_string()]))
    else {
        panic!("debio rechazar");
    };
    assert!(mensaje.contains("new failures"));
    let Err((mensaje, _)) = ratchet::check_suite(
        &BTreeSet::new(),
        &BTreeSet::from(["suite > roto".to_string()]),
    ) else {
        panic!("debio rechazar");
    };
    assert!(mensaje.contains("no longer failing"));
}

#[test]
fn suite_junit_sin_resumen_rechaza() {
    let dir = tmp();
    let reporte = escribe(dir.path(), "roto.xml", "esto no es xml <");
    let Err((mensaje, _)) = ratchet::fallos_junit(&reporte) else {
        panic!("debio rechazar");
    };
    assert!(mensaje.contains("never reached its summary"));
    let Err((mensaje, _)) = ratchet::fallos_junit(&dir.path().join("ausente.xml")) else {
        panic!("debio rechazar");
    };
    assert!(mensaje.contains("never reached its summary"));
}

#[test]
fn leer_conocidos_ausente_es_vacio() {
    let dir = tmp();
    assert_eq!(
        ratchet::leer_conocidos(&dir.path().join("no-existe.txt")).expect("vacio"),
        BTreeSet::new()
    );
}
