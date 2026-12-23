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
    let ruta =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../references/operation.md");
    let texto = std::fs::read_to_string(&ruta).expect("operation.md reads");
    assert!(texto.contains("[merge_ci]"));
    assert!(texto.contains("required forge checks"));
}

/// MERGE-ESPERA-CI-ACTIVA: this repo declares its Windows PR check in
/// `[merge_ci]` under the exact name `.github/workflows/ci.yml` produces
/// on a PR, with no `wait_min` (the default wait). CI-WINDOWS-EN-PARTES:
/// since the split, that name is the final partitioned gate job
/// (`suite-windows`), not the unpartitioned `suite` job (which renames
/// itself on PRs and main pushes so its skipped leg is never read as this
/// check while the parts are still running).
#[test]
fn own_project_declares_the_windows_check_with_default_wait() {
    let raiz = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let ruta = raiz.join(".agent-relay/proyecto.toml");
    let texto = std::fs::read_to_string(&ruta).expect("own proyecto.toml reads");
    let cfg = desde(&texto);
    assert_eq!(
        cfg.merge_ci.as_ref().map(|ci| ci.checks.clone()),
        Some(vec!["suite (windows-latest)".to_string()]),
        "this repo requires the Windows suite check green before a merge gate runs"
    );
    assert_eq!(
        cfg.merge_ci.as_ref().map(|ci| ci.espera_min_efectiva()),
        Some(45),
        "no wait_min declared: the default wait applies"
    );
    let ci = std::fs::read_to_string(raiz.join(".github/workflows/ci.yml")).expect("ci.yml reads");
    assert!(
        ci.contains("name: suite (windows-latest)"),
        "the final partitioned CI job produces exactly the declared check name on a PR"
    );
    assert!(
        ci.contains("runs-on: windows-latest") && ci.contains("--partition count:3/1"),
        "the CI parts run windows-latest on a PR"
    );
}

#[test]
fn merge_ci_absent_stays_absent() {
    let cfg = desde("");
    assert!(cfg.merge_ci.is_none());
    let cfg = desde("[merge_ci]\n");
    assert!(!cfg.merge_ci.expect("declared").activa());
}
