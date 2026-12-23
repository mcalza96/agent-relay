//! TARGET-COMPARTIDO: `[entorno_dev]` se lee tal cual, `~` expande,
//! lo malformado falla cerrado y sin la tabla no cambia nada.
//!
//! Criterios 1 (con la clave, el hijo del dev y el del gate la ven) y 2
//! (sin la clave, sin cambios) a nivel de lectura.
#![allow(clippy::expect_used)]

use std::collections::BTreeMap;

fn proyecto_con(texto: &str) -> (tempfile::TempDir, relay_config::ProyectoConfig) {
    let tmp = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(tmp.path().join(".agent-relay")).expect(".agent-relay dir");
    std::fs::write(tmp.path().join(".agent-relay/proyecto.toml"), texto).expect("fixture");
    let config = relay_config::leer(tmp.path()).expect("the fixture reads");
    (tmp, config)
}

#[test]
fn la_tabla_se_lee_tal_cual_y_el_nucleo_no_la_interpreta() {
    let (_tmp, config) =
        proyecto_con("[entorno_dev]\nCARGO_TARGET_DIR = \"/c/compartido/target\"\nOTRA = \"1\"\n");
    assert_eq!(
        config.entorno_dev,
        BTreeMap::from([
            (
                "CARGO_TARGET_DIR".to_string(),
                "/c/compartido/target".to_string()
            ),
            ("OTRA".to_string(), "1".to_string()),
        ])
    );
    assert_eq!(
        relay_config::proyecto::dev_env(&config),
        BTreeMap::from([
            (
                "CARGO_TARGET_DIR".to_string(),
                "/c/compartido/target".to_string()
            ),
            ("OTRA".to_string(), "1".to_string()),
        ])
    );
}

#[test]
fn virgulilla_en_valor_expande_a_home() {
    let _isolated_home = relay_core::testkit::IsolatedHome::new();
    let (_tmp, config) =
        proyecto_con("[entorno_dev]\nCARGO_TARGET_DIR = \"~/.cache/agent-relay/p/target\"\n");
    let env = relay_config::proyecto::dev_env(&config);
    // Sufijo en vez de prefijo exacto: otro test puede mover HOME en
    // paralelo; lo que importa es que `~` dejó de ser literal.
    let valor = env.get("CARGO_TARGET_DIR").expect("tiene la clave");
    assert!(
        std::path::Path::new(valor).ends_with(std::path::Path::new(".cache/agent-relay/p/target"))
            && !valor.starts_with('~'),
        "{valor}"
    );
}

#[test]
fn valor_no_string_falla_cerrado() {
    let tmp = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(tmp.path().join(".agent-relay")).expect("dir");
    std::fs::write(
        tmp.path().join(".agent-relay/proyecto.toml"),
        "[entorno_dev]\nCARGO_TARGET_DIR = 7\n",
    )
    .expect("fixture");
    let error = relay_config::leer(tmp.path()).expect_err("lo malformado falla");
    assert!(error.to_string().contains("CARGO_TARGET_DIR"), "{error}");
}

#[test]
fn sin_la_tabla_no_cambia_nada() {
    let (_tmp, config) = proyecto_con("gate = \"make gate\"\n");
    assert!(config.entorno_dev.is_empty());
    assert_eq!(relay_config::proyecto::dev_env(&config), BTreeMap::new());
    assert_eq!(
        relay_config::proyecto::dev_env_en(_tmp.path()),
        BTreeMap::new()
    );
}

#[test]
fn proyecto_ilegible_devuelve_vacio() {
    let tmp = tempfile::tempdir().expect("tempdir");
    assert_eq!(
        relay_config::proyecto::dev_env_en(tmp.path()),
        BTreeMap::new(),
        "sin config no hay env (fail-open en el hijo; el lector real ya falla)"
    );
}
