//! Contract and parity for both [`CliHarness`] instances (RUST-91C-CLAUDE-CODEX).
//!
//! The contract is the one every `Harness` implementation passes
//! ([`verificar_contrato`], reused verbatim, not copied): it runs here over
//! the claude instance and the codex instance, each with a fake binary.
//! The argv shapes reproduce the Python captured before deletion
//! (`paridad_91c.py` output in the ticket report).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_harness::cli_harness::{CliHarness, MODELO_CODEX};
use relay_harness::lanzar_opencode::{Arranque, Lanzar};
use relay_harness::testkit::{ficticio_para_contrato, verificar_contrato};

fn claude_falso() -> CliHarness {
    CliHarness::claude(
        "/fake/claude",
        "/s/adapters/claude/hook.js".into(),
        Box::new(|corto| (corto == "ab12").then(|| "ses-full".to_string())),
    )
}

#[test]
fn el_contrato_pasa_para_claude_y_codex_con_un_binario_falso() {
    for (nombre, mut h) in [
        ("claude", claude_falso()),
        ("codex", CliHarness::codex("/fake/codex")),
        (
            "grok",
            CliHarness::grok("/fake/grok", "/s/adapters/grok/hook.js".into()),
        ),
    ] {
        *h.nucleo_mut() = ficticio_para_contrato();
        assert_eq!(verificar_contrato(nombre, &mut h), Vec::<String>::new());
        assert!(h
            .nucleo_mut()
            .entregados()
            .contains(&("ses-1".to_string(), "aviso-1".to_string())));
    }
}

#[test]
fn lanzar_claude_lleva_el_guard_y_el_buzon_en_settings() {
    let h = claude_falso();
    let a = Arranque {
        binario: "/fake/claude",
        titulo: "dev T [P-1]",
        buzon: "PM-x",
        modelo: Some("opus"),
        ..Default::default()
    };
    let cmd = h.comando(&a).unwrap();
    assert_eq!(
        &cmd[..5],
        ["/fake/claude", "--bg", "-n", "dev T [P-1]", "--settings"]
    );
    assert_eq!(&cmd[cmd.len() - 2..], ["--model", "opus"]);
    assert!(
        cmd.windows(2).any(|w| w == ["--autocompact", "100k"]),
        "dev sessions compact around 100k: {cmd:?}"
    );
    let ajustes: serde_json::Value = serde_json::from_str(&cmd[5]).unwrap();
    assert_eq!(ajustes["env"]["AGENT_RELAY_BUZON"], "PM-x");
    let gancho = &ajustes["hooks"]["PreToolUse"][0];
    assert_eq!(gancho["matcher"], "Edit|Write|MultiEdit|Bash");
    let comando = gancho["hooks"][0]["command"].as_str().unwrap();
    assert!(comando.starts_with("node --input-type=module -e "));
    assert!(comando.contains("file:///s/adapters/claude/hook.js"));
    assert!(comando.contains("g.default.guard()"));
}

#[test]
fn lanzar_codex_es_exec_con_sandbox_y_modelo_por_defecto() {
    let h = CliHarness::codex("/fake/codex");
    let a = Arranque {
        binario: "/fake/codex",
        titulo: "dev T",
        ..Default::default()
    };
    assert_eq!(
        h.comando(&a).unwrap(),
        vec![
            "/fake/codex".to_string(),
            "exec".to_string(),
            "--json".to_string(),
            "-m".to_string(),
            MODELO_CODEX.to_string(),
            "--dangerously-bypass-approvals-and-sandbox".to_string(),
            // TURNOS-AGRUPADOS: automatic compaction around 100k (only ever
            // earlier than the model default, never later).
            "-c".to_string(),
            "model_auto_compact_token_limit=100000".to_string(),
        ]
    );
    let con_modelo = Arranque {
        binario: "/fake/codex",
        titulo: "dev T",
        modelo: Some("gpt-5"),
        ..Default::default()
    };
    let cmd = h.comando(&con_modelo).unwrap();
    assert_eq!(&cmd[3..5], ["-m", "gpt-5"]);
    assert!(
        cmd.windows(2)
            .any(|w| w == ["-c", "model_auto_compact_token_limit=100000"]),
        "dev sessions compact around 100k: {cmd:?}"
    );
}

#[test]
fn cada_sabor_lee_el_id_de_sesion_de_su_cli() {
    let claude = claude_falso();
    let codex = CliHarness::codex("/fake/codex");
    assert_eq!(
        claude.sesion_de_linea(r#"{"session_id": "s1"}"#).as_deref(),
        Some("s1")
    );
    assert_eq!(
        claude.sesion_de_linea(r#"{"sessionId": "s2"}"#).as_deref(),
        Some("s2")
    );
    assert_eq!(
        claude
            .sesion_de_linea("Starting: claude logs ab12")
            .as_deref(),
        Some("ses-full")
    );
    assert_eq!(claude.sesion_de_linea("ruido"), None);
    assert_eq!(
        codex
            .sesion_de_linea(r#"{"type": "thread.started", "thread_id": "thr-1"}"#)
            .as_deref(),
        Some("thr-1")
    );
    assert_eq!(codex.sesion_de_linea(r#"{"type": "otro"}"#), None);
}

#[test]
fn codex_y_grok_detectan_su_cuota_en_la_salida() {
    let claude = claude_falso();
    let codex = CliHarness::codex("/fake/codex");
    assert!(!claude.cuota_agotada("usage limit reached, try again at Dec 9, 2026 3:30 PM"));
    assert!(!codex.cuota_agotada("todo bien"));
    assert!(codex.cuota_agotada("usage limit reached, try again at Dec 9, 2026 3:30 PM"));
    // Literal grok 2.0.21 output when the account runs out (GROK-ENSAYO).
    let grok = grok_falso();
    assert!(grok.cuota_agotada(
        r#"{"type":"error","message":"You've hit your usage limit: Premium gives you more Agent usage, plus Grok Bot, Grok, and X."}"#
    ));
    assert!(!grok.cuota_agotada("Error: network down"));
}

fn grok_falso() -> CliHarness {
    CliHarness::grok("/fake/grok", "/s/adapters/grok/hook.js".into())
}

/// A grok harness whose guard file lands in a temp dir, never in `~/.grok`.
fn grok_con_hooks(dir: &tempfile::TempDir) -> CliHarness {
    grok_falso().con_hooks_grok(dir.path().join("hooks"))
}

#[test]
fn lanzar_grok_es_headless_con_sesion_modelo_cwd_y_buzon() {
    let tmp = tempfile::tempdir().unwrap();
    let h = grok_con_hooks(&tmp);
    let a = Arranque {
        binario: "/fake/grok",
        titulo: "dev T [P-1]",
        buzon: "dev-T",
        modelo: Some("grok-4.7"),
        directorio: Some("/w/tree"),
        ..Default::default()
    };
    let cmd = h.comando(&a).unwrap();
    assert_eq!(&cmd[..2], ["env", "AGENT_RELAY_BUZON=dev-T"]);
    // grok drops hooks from the GROK_CONFIG overlay: the guard is a file hook.
    assert!(
        !cmd.iter().any(|x| x.starts_with("GROK_CONFIG=")),
        "{cmd:?}"
    );
    let archivo = tmp.path().join("hooks").join("agent-relay.json");
    let config: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&archivo).unwrap()).unwrap();
    let grupo = &config["hooks"]["PreToolUse"][0];
    assert_eq!(grupo["matcher"], "Bash|Read|Edit|Write");
    let hook = grupo["hooks"][0]["command"].as_str().unwrap();
    assert!(hook.starts_with("node --input-type=module -e "), "{hook}");
    assert!(hook.contains("file:///s/adapters/grok/hook.js"), "{hook}");
    // ESTADO-POR-HOOKS-OPENCODE: the Stop edge hands the adapter grok's pid.
    let parada = config["hooks"]["Stop"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap();
    assert!(
        parada.starts_with("AGENT_RELAY_HOOK_PID=$PPID "),
        "{parada}"
    );
    assert_eq!(cmd[2], "/fake/grok");
    let pos = |flag: &str| {
        cmd.iter()
            .position(|x| x == flag)
            .unwrap_or_else(|| panic!("{flag} missing in {cmd:?}"))
    };
    let sesion = &cmd[pos("--session-id") + 1];
    assert_eq!(
        sesion.split('-').map(str::len).collect::<Vec<_>>(),
        [8, 4, 4, 4, 12],
        "{sesion}"
    );
    assert!(
        sesion.split('-').nth(2).unwrap().starts_with('4'),
        "{sesion}"
    );
    assert_eq!(&cmd[pos("--output-format") + 1], "json");
    assert_eq!(&cmd[pos("--permission-mode") + 1], "bypassPermissions");
    assert_eq!(&cmd[pos("-m") + 1], "grok-4.7");
    assert_eq!(&cmd[pos("--cwd") + 1], "/w/tree");
    assert_eq!(
        cmd.last().unwrap(),
        "-p",
        "arrancar appends the prompt after -p"
    );
}

#[test]
fn grok_lee_su_sesion_de_la_linea_json() {
    let h = grok_falso();
    assert_eq!(
        h.sesion_de_linea(r#"{"type":"result","session_id":"0190-abc"}"#)
            .as_deref(),
        Some("0190-abc")
    );
    assert_eq!(
        h.sesion_de_linea(r#"{"sessionId":"0190-def"}"#).as_deref(),
        Some("0190-def")
    );
    assert_eq!(h.sesion_de_linea("ruido"), None);
}

#[test]
fn grok_toma_su_sesion_del_comando() {
    let h = grok_falso();
    let cmd: Vec<String> = ["env", "grok", "--session-id", "0190-x", "-p"]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    assert_eq!(h.sesion_del_comando(&cmd).as_deref(), Some("0190-x"));
    assert_eq!(h.sesion_del_comando(&cmd[..2]), None);
}

#[test]
fn el_guard_de_grok_se_reescribe_solo_si_cambia() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hooks");
    let archivo = dir.join("agent-relay.json");
    relay_harness::cli_harness::instalar_guard_grok(&dir, "node uno").unwrap();
    let primero = std::fs::metadata(&archivo).unwrap().modified().unwrap();
    relay_harness::cli_harness::instalar_guard_grok(&dir, "node uno").unwrap();
    assert_eq!(
        std::fs::metadata(&archivo).unwrap().modified().unwrap(),
        primero
    );
    relay_harness::cli_harness::instalar_guard_grok(&dir, "node dos").unwrap();
    assert!(std::fs::read_to_string(&archivo)
        .unwrap()
        .contains("node dos"));
    assert_eq!(
        std::fs::read_dir(&dir).unwrap().count(),
        1,
        "sin temporales"
    );
}

// ESTADO-POR-HOOKS: the claude dev settings also carry the state events,
// each running the adapter's `reporte` with the claude pid from `$PPID`.
#[test]
fn lanzar_claude_lleva_los_hooks_de_estado() {
    let h = claude_falso();
    let a = Arranque {
        binario: "/fake/claude",
        titulo: "dev T [P-1]",
        buzon: "PM-x",
        ..Default::default()
    };
    let cmd = h.comando(&a).unwrap();
    let ajustes: serde_json::Value = serde_json::from_str(&cmd[5]).unwrap();
    for evento in [
        "SessionStart",
        "UserPromptSubmit",
        "Stop",
        "StopFailure",
        "SessionEnd",
    ] {
        let comando = ajustes["hooks"][evento][0]["hooks"][0]["command"]
            .as_str()
            .unwrap_or_else(|| panic!("{evento} has no hook: {ajustes}"));
        assert!(
            comando.starts_with("AGENT_RELAY_HOOK_PID=$PPID node "),
            "{comando}"
        );
        assert!(
            comando.contains("file:///s/adapters/claude/hook.js"),
            "{comando}"
        );
        assert!(comando.contains("g.default.reporte()"), "{comando}");
    }
}
