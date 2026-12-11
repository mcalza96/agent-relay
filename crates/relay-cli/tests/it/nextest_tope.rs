//! DEV-MUERE-ENTERO (criterion 4): a test that sleeps past the timeout must
//! die as a timeout instead of hanging the dev session. The 5-minute budgets
//! live in `.config/nextest.toml` (`default` and `ci`); this pins them, and
//! an ignored sleeper exercises the short trial profile by hand.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::path::PathBuf;

/// Sections of `.config/nextest.toml` by `[profile.<name>]` header.
fn perfiles() -> BTreeMap<String, String> {
    let manifiesto = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let raiz = manifiesto.ancestors().nth(2).unwrap().to_path_buf();
    let texto = std::fs::read_to_string(raiz.join(".config/nextest.toml")).unwrap();
    let mut secciones: BTreeMap<String, String> = BTreeMap::new();
    let mut actual = String::new();
    for linea in texto.lines() {
        let linea = linea.trim();
        if let Some(nombre) = linea
            .strip_prefix("[profile.")
            .and_then(|r| r.strip_suffix(']'))
        {
            actual = nombre.to_string();
        } else if !actual.is_empty() {
            secciones.entry(actual.clone()).or_default().push_str(linea);
            secciones.entry(actual.clone()).or_default().push('\n');
        }
    }
    secciones
}

/// Both live profiles kill a test that sleeps past 60 s instead of hanging
/// the session (the 13 h 50 and 2 h hangs had no timeout at all).
#[test]
fn default_and_ci_kill_a_test_that_sleeps_past_the_timeout() {
    let secciones = perfiles();
    for perfil in ["default", "ci"] {
        let cuerpo = secciones
            .get(perfil)
            .unwrap_or_else(|| panic!("{perfil} profile is missing"));
        assert!(
            cuerpo.contains("slow-timeout"),
            "{perfil} must set slow-timeout"
        );
        assert!(
            cuerpo.contains("\"60s\"") || cuerpo.contains("60s"),
            "{perfil} must time out at 60 s"
        );
        assert!(
            cuerpo.contains("terminate-after = 5"),
            "{perfil} must SIGKILL 5 s after the timeout"
        );
    }
}

/// Manual check for the short trial profile (`tope-corto`, 5 s): run
/// `cargo nextest run --profile tope-corto -E 'test(sleeper)' --run-ignored`
/// and watch nextest report a timeout instead of hanging. Ignored so the
/// default suite never pays the 30 s.
#[test]
#[ignore]
fn a_sleeper_past_the_short_trial_timeout_dies_as_a_timeout() {
    std::thread::sleep(std::time::Duration::from_secs(30));
}
