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
