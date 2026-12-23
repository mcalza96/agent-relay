//! `[merge_ci]` (MERGE-ESPERA-CI): declared checks parse, the wait
//! defaults to 45 minutes, and absent stays absent.
#![allow(clippy::unwrap_used, clippy::expect_used)]

fn desde(texto: &str) -> relay_config::ProyectoConfig {
    relay_config::proyecto::desde_texto(texto, std::path::Path::new("proyecto.toml"))
        .expect("config parses")
}

#[test]
fn merge_ci_declared_parses_and_the_wait_defaults_to_45() {
    let cfg = desde("[merge_ci]\nchecks = [\"demo-ci\"]\n");
    let ci = cfg.merge_ci.expect("[merge_ci] declared");
    assert!(ci.activa());
    assert_eq!(ci.checks, ["demo-ci"]);
    assert_eq!(ci.espera_min_efectiva(), 45);

    let cfg = desde("[merge_ci]\nchecks = [\"demo-ci\"]\nwait_min = 10\n");
    assert_eq!(cfg.merge_ci.expect("declared").espera_min_efectiva(), 10);
}

/// Point 6 of the ticket: the operator guide names the key and its rule.
#[test]
fn operation_mentions_merge_ci() {
    let ruta = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../references/operation.md");
    let texto = std::fs::read_to_string(&ruta).expect("operation.md reads");
    assert!(texto.contains("[merge_ci]"));
    assert!(texto.contains("required forge checks"));
}

#[test]
fn merge_ci_absent_stays_absent() {
    let cfg = desde("");
    assert!(cfg.merge_ci.is_none());
    let cfg = desde("[merge_ci]\n");
    assert!(!cfg.merge_ci.expect("declared").activa());
}
