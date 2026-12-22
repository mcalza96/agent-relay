//! A detached launch consumer inherits the caller's environment minus its
//! identity (2026-12-09: `inbox lanzar` fired the tick with an empty env and
//! every launch refused agent-relay for lack of AGENT_RELAY_SELF_HOSTED).

#[test]
fn the_consumer_inherits_the_environment_but_not_the_identity() {
    std::env::set_var("AGENT_RELAY_SELF_HOSTED", "/src/app");
    std::env::set_var("AGENT_RELAY_BUZON", "PM-x");
    std::env::set_var("PM_LINE", "x");
    let env = relay_engine_base::consumidor::entorno_sin_identidad(std::path::Path::new(
        "/nonexistent/skill/bin/relay",
    ));
    let tiene = |k: &str| env.iter().any(|(c, _)| c == k);
    assert!(tiene("AGENT_RELAY_SELF_HOSTED"));
    assert!(tiene("PATH"));
    assert!(!tiene("AGENT_RELAY_BUZON"));
    assert!(!tiene("PM_LINE"));
}

/// Each gate starts the next with its own environment: the machine's
/// declared temporary directory wins over whatever the caller carries, and
/// without a usable declaration the caller's stays.
#[test]
fn the_machine_temp_dir_wins_over_the_inherited_one() {
    let casa = tempfile::tempdir().unwrap();
    let tmp = casa.path().join("tmp");
    std::fs::create_dir(&tmp).unwrap();
    let relay = std::path::Path::new("/nonexistent/skill/bin/relay");
    let tmpdirs = |declarado: &std::path::Path| -> Vec<String> {
        std::fs::write(
            casa.path().join("config.toml"),
            format!("[resources]\ntmp_dir = '{}'\n", declarado.display()),
        )
        .unwrap();
        relay_engine_base::consumidor::entorno_sin_identidad_en(relay, Some(casa.path()))
            .into_iter()
            .filter(|(k, _)| k == "TMPDIR")
            .map(|(_, v)| v)
            .collect()
    };
    let heredado: Vec<String> = std::env::var("TMPDIR").into_iter().collect();
    assert_eq!(tmpdirs(&tmp), [tmp.display().to_string()]);
    assert_eq!(tmpdirs(&casa.path().join("missing")), heredado);
}
