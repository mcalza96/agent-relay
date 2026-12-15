//! `[lectura]` is a known section: the project config that declares it
//! still parses (a strict reader that refused it would break every gate
//! on main). Absent, no cap is declared and the nucleus default rules.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[test]
fn the_repo_project_config_parses_with_lectura() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let config = relay_config::proyecto::leer(&root).expect("proyecto.toml parses");
    let lectura = config.lectura.expect("[lectura] declared");
    assert_eq!(lectura.max_sin_rango, 300);
    assert_eq!(
        relay_config::proyecto::ProyectoConfig::default().lectura,
        None,
        "absent section stays absent; the nucleus default rules"
    );
}
