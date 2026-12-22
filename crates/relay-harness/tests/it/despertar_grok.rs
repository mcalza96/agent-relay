//! Grok wake harness: pid busyness, detached delivery and quota text.

#![allow(clippy::unwrap_used)]

#[cfg(target_os = "macos")]
use relay_harness::despertar_grok::spawn_desacoplado;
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
    assert!(cmd.windows(2).any(|w| w == ["--resume", "sid-9"]));
    assert!(cmd.iter().any(|a| a == "composer-2.5"));
    assert!(cmd.iter().any(|a| a == "bypassPermissions"));
}

/// Same contract as `proceso::responsable_propio` on the `arrancar` path:
/// the detached child answers for itself to macOS privacy, and it still
/// sees the launcher environment (`PATH` included). An empty slice would
/// make `posix_spawnp` of the relative `sh` fail open, and the prompt
/// would still name relay.
#[test]
#[cfg(target_os = "macos")]
fn spawn_desacoplado_the_child_answers_for_itself() {
    extern "C" {
        fn responsibility_get_pid_responsible_for_pid(pid: i32) -> i32;
    }
    let tmp = tempfile::tempdir().unwrap();
    let log = tmp.path().join("wake.log");
    let home = std::env::var("HOME").unwrap();
    let pid = spawn_desacoplado(
        &["sh".into(), "-c".into(), "echo \"$HOME\"; sleep 30".into()],
        &log,
        tmp.path(),
    )
    .unwrap();
    let pid_i = i32::try_from(pid).unwrap();
    // SAFETY: read-only libsystem query on a live pid.
    let suyo = unsafe { responsibility_get_pid_responsible_for_pid(pid_i) };
    let mut visto = String::new();
    for _ in 0..50 {
        std::thread::sleep(std::time::Duration::from_millis(20));
        visto = fs::read_to_string(&log).unwrap_or_default();
        if visto.contains(&home) {
            break;
        }
    }
    let _ = std::process::Command::new("kill")
        .arg(pid.to_string())
        .status();
    assert_eq!(
        suyo, pid_i,
        "the detached child is its own responsible process"
    );
    assert!(
        visto.contains(&home),
        "the child keeps the launcher environment: {visto}"
    );
}

#[test]
fn cuota_agotada_matches_grok_usage_limit_text() {
    assert!(cuota_agotada(
        r#"{"type":"error","message":"You've hit your usage limit: Premium …"}"#
    ));
    assert!(!cuota_agotada("network down"));
}
