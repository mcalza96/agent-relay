//! Grok wake harness: pid busyness, detached delivery and quota text.

#![allow(clippy::unwrap_used)]

use relay_harness::despertar_grok::{cuota_agotada, ocupada_por_pid, GrokDespertarHarness};
use relay_harness::Harness;
use std::fs;

#[test]
fn entregar_saves_pid_and_ocupada_blocks_a_second_delivery() {
    let tmp = tempfile::tempdir().unwrap();
    let inbox = tmp.path().join("inbox");
    fs::create_dir_all(&inbox).unwrap();
    let repo = tmp.path().join("app");
    fs::create_dir_all(&repo).unwrap();
    let hooks = tmp.path().join("hooks");
    fs::create_dir_all(&hooks).unwrap();
    let fake = tmp.path().join("grok-fake");
    fs::write(
        &fake,
        r#"#!/bin/sh
echo "{\"sessionId\":\"$3\"}"
sleep 30
"#,
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let mut h = GrokDespertarHarness::nuevo(
        &fake,
        tmp.path().join("hook.js"),
        &inbox,
        "PM-a",
        "0190abcd-abcd-4abc-abcd-abcdefabcdef",
        Some("composer-2.5".into()),
        &repo,
    )
    .con_hooks_grok(hooks);
    assert!(h.entregar("0190abcd-abcd-4abc-abcd-abcdefabcdef", "hola"));
    assert!(ocupada_por_pid(
        &inbox,
        "0190abcd-abcd-4abc-abcd-abcdefabcdef"
    ));
    assert!(h.ocupada("0190abcd-abcd-4abc-abcd-abcdefabcdef"));
    assert!(!h.entregar("0190abcd-abcd-4abc-abcd-abcdefabcdef", "otro"));
}

#[test]
fn despertar_argv_carries_resume_model_and_buzon_env() {
    let tmp = tempfile::tempdir().unwrap();
    let h = GrokDespertarHarness::nuevo(
        "/fake/grok",
        tmp.path().join("hook.js"),
        tmp.path().join("inbox"),
        "PM-x",
        "sid-9",
        Some("composer-2.5".into()),
        tmp.path(),
    );
    let cmd = h.comando_despertar("aviso-1", "sid-9", "PM-x", Some("composer-2.5"), tmp.path());
    assert_eq!(cmd[0], "env");
    assert_eq!(cmd[1], "AGENT_RELAY_BUZON=PM-x");
    assert_eq!(cmd[2], "/fake/grok");
    assert!(cmd.iter().any(|a| a == "aviso-1"));
    assert!(cmd.iter().any(|a| a == "sid-9"));
    assert!(cmd.iter().any(|a| a == "composer-2.5"));
    assert!(cmd.iter().any(|a| a == "bypassPermissions"));
}

#[test]
fn cuota_agotada_matches_grok_usage_limit_text() {
    assert!(cuota_agotada(
        r#"{"type":"error","message":"You've hit your usage limit: Premium …"}"#
    ));
    assert!(!cuota_agotada("network down"));
}
