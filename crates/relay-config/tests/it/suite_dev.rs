//! `[suite-dev]` is a known section: the project config that declares it
//! still parses (a strict reader that refused it broke every gate on main).
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[test]
fn the_repo_project_config_parses_with_suite_dev() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let config = relay_config::proyecto::leer(&root).expect("proyecto.toml parses");
    let suite = config.suite_dev.expect("[suite-dev] declared");
    assert!(suite.completa.iter().any(|c| c == "cargo test --workspace"));
    assert!(suite.marcadores.iter().any(|m| m == "--exact"));
    assert!(suite.seleccion.is_some());
}
