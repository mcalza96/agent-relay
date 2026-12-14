//! `[lectura]` is a known section: the cap the shared guard enforces in
//! dev sessions still parses (a strict reader that refused it broke every
//! gate on main, same as `[suite-dev]` before it).
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[test]
fn the_repo_project_config_parses_with_lectura() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let config = relay_config::proyecto::leer(&root).expect("proyecto.toml parses");
    let lectura = config.lectura.expect("[lectura] declared");
    assert_eq!(lectura.max_sin_rango, 300);
    assert_eq!(
        lectura.max_sin_rango,
        relay_core::lectura_acotada::MAX_LINES_WITHOUT_RANGE,
        "config matches the nucleus default"
    );
}

#[test]
fn lectura_defaults_to_the_nucleus_cap_when_absent() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("proyecto.toml"), "[topes]\n").expect("fixture");
    let config = relay_config::proyecto::leer(dir.path()).expect("minimal config parses");
    assert!(config.lectura.is_none(), "absent section stays absent");
}
