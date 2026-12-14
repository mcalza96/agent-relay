//! The opencode launch command and its session id (RUST-91A-LANZADOR).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_harness::lanzar_opencode::{
    comando, sesion_de_linea, Arranque, Lanzar, LanzarOpencode, SOLO_LECTURA,
};

#[test]
fn a_plain_request_runs_with_its_title_and_json_output() {
    let a = Arranque {
        binario: "oc",
        titulo: "dev T [P]",
        ..Default::default()
    };
    let cmd = LanzarOpencode.comando(&a).unwrap();
    assert_eq!(
        cmd,
        ["oc", "run", "--title", "dev T [P]", "--format", "json"]
    );
}

#[test]
fn the_read_only_profile_denies_all_but_its_output_and_needs_one() {
    assert!(comando("oc", "t", Some(SOLO_LECTURA), None).is_err());
    let cmd = comando("oc", "t", Some(SOLO_LECTURA), Some("/r/out.md")).unwrap();
    assert_eq!(&cmd[2..6], ["oc", "--standalone", "run", "--agent"]);
    let config: serde_json::Value =
        serde_json::from_str(cmd[1].strip_prefix("OPENCODE_CONFIG_CONTENT=").unwrap()).unwrap();
    let reglas = config["agents"]["caza-solo-lectura"]["permissions"]
        .as_array()
        .unwrap();
    assert_eq!(reglas.last().unwrap()["resource"], "/r/out.md");
    assert!(reglas[..5].iter().all(|r| r["effect"] == "deny"));
}

#[test]
fn only_a_ses_id_in_a_json_line_is_a_session() {
    assert_eq!(
        sesion_de_linea(r#"{"sessionID":"ses_abc"}"#).as_deref(),
        Some("ses_abc")
    );
    assert_eq!(sesion_de_linea(r#"{"sessionID":"abc"}"#), None);
    assert_eq!(sesion_de_linea("no json"), None);
}

#[test]
fn claude_runs_in_background_with_the_guard_hook_and_its_mailbox() {
    use relay_harness::lanzar_claude::LanzarClaude;
    let c = LanzarClaude {
        hook_js: "/s/adapters/claude/hook.js".into(),
        agente: Box::new(|corto| (corto == "ab12").then(|| "ses-full".to_string())),
    };
    let a = Arranque {
        binario: "claude",
        titulo: "dev T",
        buzon: "PM-x",
        modelo: Some("opus"),
        ..Default::default()
    };
    let cmd = c.comando(&a).unwrap();
    assert_eq!(&cmd[..5], ["claude", "--bg", "-n", "dev T", "--settings"]);
    assert_eq!(&cmd[6..], ["--model", "opus"]);
    let ajustes: serde_json::Value = serde_json::from_str(&cmd[5]).unwrap();
    assert_eq!(ajustes["env"]["AGENT_RELAY_BUZON"], "PM-x");
    assert!(ajustes["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap()
        .contains("file:///s/adapters/claude/hook.js"));
    assert_eq!(
        c.sesion_de_linea(r#"{"session_id":"s1"}"#).as_deref(),
        Some("s1")
    );
    assert_eq!(
        c.sesion_de_linea("run: claude logs ab12 to follow")
            .as_deref(),
        Some("ses-full")
    );
    assert_eq!(c.sesion_de_linea("claude logs zz99"), None);
}

#[test]
fn only_the_opencode_usage_limit_text_is_an_exhausted_quota() {
    use relay_harness::lanzar_opencode::{Lanzar, LanzarOpencode};
    assert!(LanzarOpencode.cuota_agotada("Error: Usage limit reached for today"));
    assert!(!LanzarOpencode.cuota_agotada("Error: network down"));
}

/// The opencode dev launch carries the compaction buffer (TURNOS-AGRUPADOS):
/// inline config merges over the user files, so only `compaction` changes.
#[test]
fn the_opencode_launch_sets_the_compaction_buffer_around_100k() {
    use relay_harness::lanzar_opencode::{
        config_compactacion, Lanzar, LanzarOpencode, COMPACTACION_BUFFER_TOKENS,
    };
    assert_eq!(COMPACTACION_BUFFER_TOKENS, 100_000);
    let cfg: serde_json::Value = serde_json::from_str(&config_compactacion()).unwrap();
    assert_eq!(cfg["compaction"]["buffer"], 100_000);
    let extra = LanzarOpencode.env_extra();
    assert_eq!(extra.len(), 1);
    assert_eq!(extra[0].0, "OPENCODE_CONFIG_CONTENT");
    let cfg: serde_json::Value = serde_json::from_str(&extra[0].1).unwrap();
    assert_eq!(cfg["compaction"]["buffer"], 100_000);
}

/// The read-only profile keeps its permission lock and the same buffer.
#[test]
fn the_read_only_profile_keeps_its_lock_and_the_compaction_buffer() {
    let cmd = comando("oc", "t", Some(SOLO_LECTURA), Some("/r/out.md")).unwrap();
    let config: serde_json::Value =
        serde_json::from_str(cmd[1].strip_prefix("OPENCODE_CONFIG_CONTENT=").unwrap()).unwrap();
    assert_eq!(config["compaction"]["buffer"], 100_000);
    assert!(config["agents"]["caza-solo-lectura"].is_object());
}
