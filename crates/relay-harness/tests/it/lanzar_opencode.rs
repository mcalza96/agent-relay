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
        [
            "env",
            "OPENCODE_CONFIG_CONTENT={\"compaction\":{\"buffer\":100000}}",
            "oc",
            "--standalone",
            "run",
            "--title",
            "dev T [P]",
            "--format",
            "json"
        ]
    );
}

/// TMP-DEV-SE-ACUMULA (test del adapter): a plain dev launch runs on a
/// private server, never on the shared background service. The service
/// process's env is the service's, so a shell there would not see the
/// dev's `TMPDIR` inside its worktree (`recursos::dev_tmpdir`): that is
/// how test leftovers ended up under the shared temp store, outliving
/// every request. The read-only profile already launched this way; now
/// every launch does, and `sesion::es_corrida` still recognizes the run.
#[test]
fn a_plain_request_runs_on_a_private_server_so_its_shell_sees_its_env() {
    let a = Arranque {
        binario: "oc",
        titulo: "dev T [P]",
        ..Default::default()
    };
    let cmd = LanzarOpencode.comando(&a).unwrap();
    assert!(
        cmd.windows(3).any(|w| w == ["oc", "--standalone", "run"]),
        "a private server makes the launcher's env (the dev's worktree \
         TMPDIR) the shell's env by construction: {cmd:?}"
    );
}

/// TURNOS-AGRUPADOS: the compaction buffer rides the launch env as a merge
/// override (~100k of usable conversation), never as a replacement config.
#[test]
fn a_plain_request_compacts_around_100k_tokens() {
    use relay_harness::lanzar_opencode::config_lanzamiento;
    let config: serde_json::Value = serde_json::from_str(&config_lanzamiento(&[])).unwrap();
    assert_eq!(config["compaction"]["buffer"], 100000);
    let a = Arranque {
        binario: "oc",
        titulo: "t",
        ..Default::default()
    };
    let cmd = LanzarOpencode.comando(&a).unwrap();
    assert!(
        cmd[1].starts_with("OPENCODE_CONFIG_CONTENT="),
        "the compaction override travels in the env, not in a prompt: {cmd:?}"
    );
}

/// MAPA-COMO-HERRAMIENTA: every map tool the project declares reaches the
/// dev's harness config as an MCP server, so `mcview_orient` and
/// `codegraph_context` are first-class tools instead of CLIs to remember.
#[test]
fn declared_map_tools_become_mcp_servers_of_the_launch() {
    let herramientas = vec!["mcview".to_string(), "codegraph".to_string()];
    let a = Arranque {
        binario: "oc",
        titulo: "t",
        herramientas: &herramientas,
        ..Default::default()
    };
    let cmd = LanzarOpencode.comando(&a).unwrap();
    let config: serde_json::Value =
        serde_json::from_str(cmd[1].strip_prefix("OPENCODE_CONFIG_CONTENT=").unwrap()).unwrap();
    assert_eq!(config["mcp"]["mcview"]["type"], "local");
    assert_eq!(config["mcp"]["mcview"]["enabled"], true);
    assert_eq!(
        config["mcp"]["mcview"]["command"],
        serde_json::json!(["mcview", "--mcp"])
    );
    assert_eq!(
        config["mcp"]["codegraph"]["command"],
        serde_json::json!(["codegraph", "serve", "--mcp"])
    );
    assert_eq!(config["compaction"]["buffer"], 100000);

    // A name the adapter does not know is skipped, never an error.
    let otro = vec!["otro".to_string()];
    let sin = Arranque {
        binario: "oc",
        titulo: "t",
        herramientas: &otro,
        ..Default::default()
    };
    let cmd = LanzarOpencode.comando(&sin).unwrap();
    assert_eq!(
        cmd[1],
        "OPENCODE_CONFIG_CONTENT={\"compaction\":{\"buffer\":100000}}"
    );
}

#[test]
fn the_read_only_profile_denies_all_but_its_output_and_needs_one() {
    assert!(comando("oc", "t", Some(SOLO_LECTURA), None, &[]).is_err());
    let cmd = comando("oc", "t", Some(SOLO_LECTURA), Some("/r/out.md"), &[]).unwrap();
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
fn the_role_model_rides_the_argv() {
    let a = Arranque {
        binario: "oc",
        titulo: "t",
        modelo: Some("opencode-go/subq-savant-1.4-free"),
        ..Default::default()
    };
    let cmd = LanzarOpencode.comando(&a).unwrap();
    assert_eq!(
        &cmd[cmd.len() - 2..],
        ["--model", "opencode-go/subq-savant-1.4-free"]
    );
}

/// LANZAMIENTO-SIN-DEV: the adapter translates its own signs into the
/// nucleus enum; the engine never reads harness text.
#[test]
fn the_service_down_is_a_typed_cause_not_a_dev_failure() {
    use relay_core::evento::CausaCaida;
    use relay_harness::arrancar::SinSesion;
    let falla = |salida: &str| SinSesion {
        salida: salida.to_string(),
        codigo: Some(1),
        agotado: false,
        sesion: None,
    };
    assert_eq!(
        LanzarOpencode.causa(&falla("Error: connect ECONNREFUSED 127.0.0.1:4096")),
        CausaCaida::ServicioCaido
    );
    assert_eq!(
        LanzarOpencode.causa(&falla("panic: no such file")),
        CausaCaida::ProcesoTerminado
    );
    let sin_mensaje = SinSesion {
        salida: "{\"sessionID\":\"ses_1\"}".into(),
        codigo: Some(0),
        agotado: false,
        sesion: Some("ses_1".into()),
    };
    assert_eq!(
        LanzarOpencode.causa(&sin_mensaje),
        CausaCaida::SesionSinMensaje
    );
}

#[test]
fn a_model_is_offered_only_when_models_lists_it() {
    use relay_harness::lanzar_opencode::modelos_contiene;
    let salida = "opencode-go/muse-ember-1.1\nopencode-go/subq-savant-1.4-free\n";
    assert!(modelos_contiene(salida, "opencode-go/subq-savant-1.4-free"));
    assert!(modelos_contiene(
        salida,
        "opencode-go/subq-savant-1.4-free#fast"
    ));
    assert!(!modelos_contiene(salida, "opencode-go/muse-ember-1.1-free"));
    assert!(!modelos_contiene("", "opencode-go/subq-savant-1.4-free"));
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
    assert_eq!(&cmd[6..], ["--autocompact", "100k", "--model", "opus"]);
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
fn claude_minimal_call_is_foreground_without_bg() {
    use relay_harness::lanzar_claude::LanzarClaude;
    let c = LanzarClaude {
        hook_js: "/s/adapters/claude/hook.js".into(),
        agente: Box::new(|_| None),
    };
    let a = Arranque {
        binario: "claude",
        titulo: "dev T",
        buzon: "PM-x",
        modelo: Some("opus"),
        ..Default::default()
    };
    // One foreground `-p` call with the model: a `--bg` spawn would
    // return at once and leave a session alive, proving nothing.
    assert_eq!(
        c.comando_minimo(&a).unwrap(),
        ["claude", "-p", "--model", "opus"]
    );
    let sin_modelo = Arranque {
        binario: "claude",
        ..Default::default()
    };
    assert_eq!(c.comando_minimo(&sin_modelo).unwrap(), ["claude", "-p"]);
}

#[test]
fn minimal_call_defaults_to_the_launch_argv() {
    let a = Arranque {
        binario: "opencode",
        titulo: "dev T",
        ..Default::default()
    };
    assert_eq!(
        LanzarOpencode.comando_minimo(&a).unwrap(),
        LanzarOpencode.comando(&a).unwrap()
    );
}

#[test]
fn only_the_opencode_usage_limit_text_is_an_exhausted_quota() {
    use relay_harness::lanzar_opencode::{Lanzar, LanzarOpencode};
    assert!(LanzarOpencode.cuota_agotada("Error: Usage limit reached for today"));
    assert!(!LanzarOpencode.cuota_agotada("Error: network down"));
}
