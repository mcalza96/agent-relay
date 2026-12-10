//! The nextest ceiling exists and a sleeper proves it (DEV-MUERE-ENTERO).
//!
//! `slow-timeout` in `default` and `ci` kills a hanging test after five
//! minutes; the `tope-corto` profile replays the same verdict in seconds.
//! Run the proof with:
//! `cargo nextest run -p relay-core --profile tope-corto --run-ignored sleeper`
//! and expect a timeout, not a pass.
#![allow(clippy::expect_used)]

use std::collections::HashMap;
use std::time::Duration;

/// `[profile.x]` sections mapped to their `key = value` lines.
fn secciones(texto: &str) -> HashMap<String, Vec<String>> {
    let mut mapa: HashMap<String, Vec<String>> = HashMap::new();
    let mut actual = String::new();
    for linea in texto.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if linea.starts_with('[') && !linea.starts_with("[[") {
            actual = linea
                .trim_matches(|c| c == '[' || c == ']')
                .trim_matches('"')
                .to_string();
        } else if !actual.is_empty() && !linea.starts_with('#') {
            mapa.entry(actual.clone()).or_default().push(linea.to_string());
        }
    }
    mapa
}

fn config() -> String {
    let ruta = format!(
        "{}/../../.config/nextest.toml",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&ruta).expect("nextest config exists")
}

/// Both real profiles cap a hanging test at five minutes.
#[test]
fn slow_timeout_is_configured_for_default_and_ci() {
    let mapa = secciones(&config());
    for perfil in ["profile.default", "profile.ci"] {
        let lineas = mapa.get(perfil).expect("the profile exists");
        let techo = lineas.iter().find(|l| l.starts_with("slow-timeout"));
        let techo = techo.expect("slow-timeout is set");
        assert!(
            techo.contains("60s") && techo.contains("terminate-after = 5"),
            "{perfil} kills a hanging test after five minutes ({techo})"
        );
    }
}

/// The short-ceiling profile exists for the timeout proof.
#[test]
fn the_short_ceiling_profile_exists() {
    let mapa = secciones(&config());
    let lineas = mapa
        .get("profile.tope-corto")
        .expect("tope-corto exists");
    let techo = lineas
        .iter()
        .find(|l| l.starts_with("slow-timeout"))
        .expect("tope-corto caps slow tests");
    assert!(
        techo.contains('5') && techo.contains("terminate-after = 1"),
        "tope-corto kills in seconds, not minutes ({techo})"
    );
}

/// The timeout proof: under `tope-corto` nextest terminates this sleeper
/// instead of waiting for it. Ignored in normal runs (it sleeps two minutes).
#[test]
#[ignore]
fn sleeper_exceeds_the_short_cap() {
    std::thread::sleep(Duration::from_secs(120));
}
