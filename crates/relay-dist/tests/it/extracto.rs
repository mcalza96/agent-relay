//! SKILL-DEV-EXTRACTO: el extracto del dev sale de la skill, con solo lo
//! suyo y sin nombrar la skill completa.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_dist::extracto;
use std::path::{Path, PathBuf};

fn skill() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn el_extracto_lleva_solo_lo_del_dev() {
    let texto = extracto::dev(&skill()).expect("extracto desde la skill");
    for titulo in [
        "## Entrega",
        "## Evidencia literal",
        "## Prohibido",
        "## Antes de tocar código (regla 13)",
        "## Tests rápidos",
    ] {
        assert!(texto.contains(titulo), "falta {titulo}:\n{texto}");
    }
    // Contenido de cada familia, no solo los títulos.
    for frase in [
        "One-shot devs, strictly",
        "## Logbook",
        "Evidence is literal",
        "El dev no saca capturas",
        "The real output of case X passes",
        "mcview --orient",
        "Never add a second reader",
        "Don't re-run the suite",
        "Do not raise the timeout",
    ] {
        assert!(texto.contains(frase), "falta «{frase}»:\n{texto}");
    }
    // BUROCRACIA-DEV (dueño 2026-12-21): what the dev does not act on stays
    // out: board states, the report format a machine checks, the Python-era
    // test protocol, and pasting map outputs.
    for fuera in [
        "estado_derivado",
        "No hand-written diffs",
        "Unit by default",
        "pasted as in",
        "long enough timeout",
        "If it takes longer than the timeout",
    ] {
        assert!(!texto.contains(fuera), "sobra «{fuera}»:\n{texto}");
    }
}

/// El candado: el extracto no nombra `SKILL.md` ni `references/`.
#[test]
fn el_extracto_no_nombra_la_skill_completa() {
    let texto = extracto::dev(&skill()).expect("extracto desde la skill");
    assert_eq!(extracto::nombre_vetado(&texto), None, "{texto}");
}

/// Es una fracción de la skill, no la skill: menos de la mitad de
/// `SKILL.md` más su referencia de prompts.
#[test]
fn el_extracto_es_una_fraccion_de_la_skill() {
    let raiz = skill();
    let completo = ["SKILL.md", "references/prompts.md"]
        .iter()
        .map(|f| {
            std::fs::read_to_string(raiz.join(f))
                .unwrap_or_default()
                .len()
        })
        .sum::<usize>();
    let texto = extracto::dev(&raiz).expect("extracto desde la skill");
    assert!(
        texto.len() * 2 < completo,
        "extracto {} vs skill {}",
        texto.len(),
        completo
    );
}

/// Un encabezado renombrado falla nombrando la fuente; el lanzador lo
/// trata como «sin extracto» y no frena.
#[test]
fn un_encabezado_renombrado_falla_nombrando_la_fuente() {
    let d = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(d.path().join("references")).expect("mkdir");
    std::fs::write(d.path().join("references/rules.md"), "# nada\n").expect("rules");
    let e = extracto::dev(d.path()).expect_err("sin reglas no hay extracto");
    assert!(
        e.contains("The thirteen rules") || e.contains("regla 8"),
        "{e}"
    );
}

/// EXISTS-SIRVE-EN-RUST: la regla de `--exists` ya no excluye Rust; pide
/// mcview 0.7.7+ y distingue la pista de forma (`⚠`) de la de nombre (`·`).
#[test]
fn el_extracto_no_excluye_rust_en_exists() {
    let texto = extracto::dev(&skill()).expect("extracto desde la skill");
    assert!(
        texto.contains("In Rust it requires mcview 0.7.7"),
        "falta la versión mínima para Rust:\n{texto}"
    );
    assert!(
        texto.contains("same shape") && texto.contains("⚠"),
        "falta la pista de misma forma:\n{texto}"
    );
    assert!(
        texto.contains("only share the name") && texto.contains("·"),
        "falta la pista de solo nombre:\n{texto}"
    );
}

/// El archivo versionado en `.agent-relay/` es exactamente lo que genera
/// `relay generar`: nadie lo edita a mano.
#[test]
fn el_extracto_versionado_es_el_generado() {
    let raiz = skill();
    let generado = extracto::dev(&raiz).expect("extracto desde la skill");
    let versionado = std::fs::read_to_string(raiz.join(".agent-relay").join(extracto::ARCHIVO))
        .expect("extracto versionado");
    assert_eq!(versionado, generado, "regenera con `relay generar`");
}
