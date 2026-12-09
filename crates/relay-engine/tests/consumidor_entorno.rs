//! A detached consumer inherits the caller's environment minus its identity
//! (2026-12-09: `inbox lanzar` fired the tick with an empty env and every
//! launch refused agent-relay for lack of SCRUM_SELF_HOSTED).

#[test]
fn the_consumer_inherits_the_environment_but_not_the_identity() {
    std::env::set_var("SCRUM_SELF_HOSTED", "/src/app");
    std::env::set_var("AGENT_RELAY_BUZON", "PM-x");
    let env = relay_engine::consumidor::entorno_heredado();
    let tiene = |k: &str| env.iter().any(|(c, _)| c == k);
    assert!(tiene("SCRUM_SELF_HOSTED"));
    assert!(tiene("PATH"));
    assert!(!tiene("AGENT_RELAY_BUZON"));
}
