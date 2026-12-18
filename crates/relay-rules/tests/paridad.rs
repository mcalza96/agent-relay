//! Parity with the captured Python rule outputs (RUST-43).
//!
//! Fixtures in `paridad/` were produced by `/tmp/captura_paridad_43.py`
//! (never committed) over throwaway repos: each holds the raw inputs the
//! Python bridges gathered plus the outputs they returned. Every rule must
//! reproduce its output byte-for-byte from the embedded inputs; no git,
//! no network, no real data.

use std::collections::BTreeMap;

use relay_rules::diff::{parse_diff, ArchivoDiff};
use relay_rules::files::neto_python;
use relay_rules::locks::veredicto;
use relay_rules::presign::{chequear, Entrada};
use relay_rules::red::es_test;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct Red {
    globs: String,
    es_test: BTreeMap<String, bool>,
}

#[derive(Debug, Deserialize)]
struct Locks {
    borrados: Vec<(String, String, String)>,
    motivo: String,
    resumen: String,
}

#[derive(Debug, Deserialize)]
struct Fixture {
    diff: String,
    archivos: BTreeMap<String, ArchivoDiff>,
    conflictos: Vec<String>,
    borrados: Vec<(String, String, String)>,
    chequear: relay_rules::presign::Salida,
    numstat: Vec<String>,
    neto: i64,
    red: Red,
    locks: Locks,
}

fn cargar(nombre: &str) -> Fixture {
    let ruta = format!("{}/tests/paridad/{nombre}.json", env!("CARGO_MANIFEST_DIR"));
    let texto = std::fs::read_to_string(&ruta).unwrap_or_else(|_| panic!("lee {ruta}"));
    serde_json::from_str(&texto).unwrap_or_else(|_| panic!("parsea {ruta}"))
}

fn entrada(f: &Fixture) -> Entrada {
    Entrada {
        archivos: f.archivos.clone(),
        conflictos: f.conflictos.clone(),
        borrados_resumen: f.locks.resumen.clone(),
        borrados: f.borrados.clone(),
        es_test: f.red.es_test.clone(),
    }
}

fn paridad(nombre: &str) {
    let f = cargar(nombre);

    assert_eq!(parse_diff(&f.diff), f.archivos, "{nombre}: diff");
    assert_eq!(chequear(&entrada(&f)), f.chequear, "{nombre}: chequear");
    assert_eq!(neto_python(&f.numstat.join("\n")), f.neto, "{nombre}: neto");

    for (ruta, esperado) in &f.red.es_test {
        assert_eq!(
            es_test(ruta, &f.red.globs),
            *esperado,
            "{nombre}: es_test {ruta}"
        );
    }

    let hay = !f.locks.borrados.is_empty();
    match veredicto(hay, &f.locks.motivo, &f.locks.resumen) {
        relay_rules::locks::Veredicto::Verde => assert!(!hay, "{nombre}: verde con borrados"),
        relay_rules::locks::Veredicto::ConMotivo(_) => {
            assert!(hay, "{nombre}: motivo sin borrados")
        }
        relay_rules::locks::Veredicto::Rechazo(texto) => {
            assert!(hay, "{nombre}: rechazo sin borrados");
            assert!(
                texto.starts_with("candados: el PR borra "),
                "{nombre}: rechazo"
            );
            assert!(texto.contains(&f.locks.resumen), "{nombre}: resumen");
        }
    }
}

#[test]
fn f1_verde() {
    paridad("f1");
}

#[test]
fn f2_todas_las_reglas() {
    paridad("f2");
}

#[test]
fn f3_borrado_y_conflicto() {
    paridad("f3");
}

#[test]
fn f4_solo_prosa() {
    paridad("f4");
}

#[test]
fn f4b_solo_tests() {
    paridad("f4b");
}

#[test]
fn f5_neto() {
    paridad("f5");
}
