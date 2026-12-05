//! Parity with the captured Python rule outputs (RUST-43).
//!
//! Fixtures in `paridad/` were produced by `/tmp/captura_paridad_43.py`
//! (never committed) over throwaway repos: each holds the raw inputs the
//! Python bridges gathered plus the outputs they returned. Every rule must
//! reproduce its output byte-for-byte from the embedded inputs; no git,
//! no network, no real data.

use std::collections::{BTreeMap, BTreeSet};

use relay_rules::deuda::{parse_deuda, topes_r5};
use relay_rules::diff::{parse_diff, ArchivoDiff};
use relay_rules::files::{
    combinar_renames, neto_python, renames_de_movidos, renames_por_git, versionados_desde_ls,
};
use relay_rules::locks::veredicto;
use relay_rules::presign::{chequear, Entrada, TextoRev};
use relay_rules::red::{es_test, ruta_solo_tests, solo_prosa, tests_del_pr};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct Red {
    solo_prosa: bool,
    tests_del_pr: Vec<String>,
    tiene_tests_glob: bool,
    globs: String,
    en_head: Vec<String>,
    archivos: Vec<String>,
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
    textos: BTreeMap<String, TextoRev>,
    conflictos: Vec<String>,
    deuda_txt: String,
    deuda_r5: BTreeMap<String, u64>,
    borrados: Vec<(String, String, String)>,
    chequear: relay_rules::presign::Salida,
    numstat: Vec<String>,
    neto: i64,
    red: Red,
    locks: Locks,
    modulos: BTreeMap<String, (String, String)>,
    #[serde(default)]
    name_status: Vec<String>,
    #[serde(default)]
    renames_git: BTreeMap<String, String>,
    #[serde(default)]
    renames_sintetico: BTreeMap<String, String>,
    #[serde(default)]
    nucleo: Vec<String>,
    #[serde(default)]
    ls_files: Vec<String>,
}

fn cargar(nombre: &str) -> Fixture {
    let ruta = format!("{}/tests/paridad/{nombre}.json", env!("CARGO_MANIFEST_DIR"));
    let texto = std::fs::read_to_string(&ruta).unwrap_or_else(|_| panic!("lee {ruta}"));
    serde_json::from_str(&texto).unwrap_or_else(|_| panic!("parsea {ruta}"))
}

/// Dotted module -> repo path (`_ruta_modulo`).
fn rutas_modulo(modulos: &BTreeMap<String, (String, String)>) -> BTreeMap<String, String> {
    modulos
        .iter()
        .map(|(dotted, (paquete, modulo))| {
            let ruta = if modulo == "__init__" {
                format!("scripts/{paquete}/__init__.py")
            } else {
                format!("scripts/{paquete}/{modulo}.py")
            };
            (dotted.clone(), ruta)
        })
        .collect()
}

fn entrada(f: &Fixture) -> Entrada {
    Entrada {
        archivos: f.archivos.clone(),
        textos: f.textos.clone(),
        deuda_txt: f.deuda_txt.clone(),
        conflictos: f.conflictos.clone(),
        borrados_resumen: f.locks.resumen.clone(),
        borrados: f.borrados.clone(),
        es_test: f.red.es_test.clone(),
        modulos: rutas_modulo(&f.modulos),
    }
}

fn paridad(nombre: &str, solo_tests: bool) {
    let f = cargar(nombre);

    assert_eq!(parse_diff(&f.diff), f.archivos, "{nombre}: diff");
    assert_eq!(chequear(&entrada(&f)), f.chequear, "{nombre}: chequear");
    assert_eq!(neto_python(&f.numstat.join("\n")), f.neto, "{nombre}: neto");

    assert_eq!(
        solo_prosa(&f.red.archivos),
        f.red.solo_prosa,
        "{nombre}: prosa"
    );
    let en_head: BTreeSet<String> = f.red.en_head.iter().cloned().collect();
    assert_eq!(
        tests_del_pr(&f.red.archivos, &en_head, &f.red.globs),
        f.red.tests_del_pr,
        "{nombre}: tests_del_pr"
    );
    assert_eq!(
        ruta_solo_tests(&f.red.archivos, f.red.tiene_tests_glob, &f.red.globs).is_some(),
        solo_tests,
        "{nombre}: solo_tests"
    );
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

    let deuda = parse_deuda(Some(f.deuda_txt.as_str())).unwrap_or_default();
    let topes: BTreeMap<String, u64> = topes_r5(&deuda).into_iter().collect();
    assert_eq!(topes, f.deuda_r5, "{nombre}: topes");
}

#[test]
fn f1_verde() {
    paridad("f1", false);
}

#[test]
fn f2_todas_las_reglas() {
    paridad("f2", false);
}

#[test]
fn f3_borrado_y_conflicto() {
    paridad("f3", false);
}

#[test]
fn f4_solo_prosa() {
    paridad("f4", false);
}

#[test]
fn f4b_solo_tests() {
    // f4b also touches prose, so the routing stays off; the all-tests path
    // is covered by `ruta_solo_tests_todo_tests` in red.rs.
    paridad("f4b", false);
}

#[test]
fn f5_neto_renames_nucleo() {
    let f = cargar("f5");
    paridad("f5", false);

    assert_eq!(
        renames_por_git(&f.name_status.join("\n")),
        f.renames_git,
        "f5: renames git"
    );
    let tabla = BTreeMap::from([(
        "worktree.viejo".to_string(),
        ("worktree".to_string(), "nuevo".to_string()),
    )]);
    let sintetico = "A\tscripts/worktree/nuevo.py\nM\tscripts/worktree/viejo.py\n";
    assert_eq!(
        renames_de_movidos(sintetico, &tabla),
        f.renames_sintetico,
        "f5: renames movidos"
    );
    let combinados = combinar_renames(
        renames_por_git(&f.name_status.join("\n")),
        renames_de_movidos(sintetico, &tabla),
    );
    assert!(combinados.contains_key("scripts/worktree/viejo.py"));

    // `ls-files` rules: the walk would see `suelto.py`, the tree does not.
    let rels = versionados_desde_ls(&f.ls_files.join("\n"));
    let raiz = f.nucleo[0].split("scripts/").next().unwrap_or("");
    assert!(!raiz.is_empty(), "f5: raiz comun");
    assert!(
        f.nucleo.iter().all(|p| p.starts_with(raiz)),
        "f5: un solo arbol"
    );
    let desde_nucleo: Vec<String> = {
        let mut v: Vec<String> = f
            .nucleo
            .iter()
            .map(|p| match p.rfind("scripts/") {
                Some(i) => p[i..].to_string(),
                None => p.clone(),
            })
            .collect();
        v.sort();
        v
    };
    assert_eq!(rels, desde_nucleo, "f5: nucleo");
}
