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
fn solo_codex_detecta_su_cuota_en_la_salida() {
    let claude = claude_falso();
    let codex = CliHarness::codex("/fake/codex");
    assert!(!claude.cuota_agotada("usage limit reached, try again at Dec 9, 2026 3:30 PM"));
    assert!(!codex.cuota_agotada("todo bien"));
    assert!(codex.cuota_agotada("usage limit reached, try again at Dec 9, 2026 3:30 PM"));
}

#[test]
fn avisar_es_el_mismo_resume_que_corria_el_wake() {
    let claude = claude_falso();
    assert_eq!(
        claude.comando_aviso("aviso-1", "ses-1", None),
        vec![
            "/fake/claude".to_string(),
            "-p".to_string(),
            "aviso-1".to_string(),
            "--resume".to_string(),
            "ses-1".to_string(),
            "--output-format".to_string(),
            "json".to_string(),
        ]
    );
    let codex = CliHarness::codex("/fake/codex");
    assert_eq!(
        codex.comando_aviso("aviso-2", "thr-9", None),
        [
            "/fake/codex",
            "exec",
            "resume",
            "thr-9",
            "aviso-2",
            "--dangerously-bypass-approvals-and-sandbox",
            "-m",
            MODELO_CODEX,
        ]
    );
    assert!(codex
        .comando_aviso("aviso-2", "thr-9", Some("gpt-5"))
        .ends_with(&["-m".to_string(), "gpt-5".to_string()]));
}
