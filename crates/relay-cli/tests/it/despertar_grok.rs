//! `relay despertar` with a grok registry row and a fake grok binary
//! (a `sh` script on PATH: unix only).
#![cfg(unix)]
#![allow(clippy::unwrap_used)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

fn relay_bin() -> std::path::PathBuf {
    std::env::var("CARGO_BIN_EXE_relay")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/debug/relay"))
}

#[test]
fn despertar_entrega_con_resume_modelo_y_buzon_env() {
    let tmp = tempfile::tempdir().unwrap();
    let gestion = tmp.path().join("gestion");
    let inbox = gestion.join("inbox");
    let repo = tmp.path().join("app");
    fs::create_dir_all(&inbox).unwrap();
    fs::create_dir_all(inbox.join(".relay")).unwrap();
    fs::create_dir_all(repo.join(".git")).unwrap();
    fs::create_dir_all(repo.join(".agent-relay")).unwrap();
    fs::write(
        repo.join(".agent-relay/proyecto.toml"),
        "[roles.sup-a]\nbuzon = \"PM-a\"\nharness = \"grok\"\nmodelo = \"composer-2.5\"\n",
    )
    .unwrap();
    let casa = tmp.path().join("casa");
    fs::create_dir_all(&casa).unwrap();
    fs::write(
        casa.join("proyectos.toml"),
        format!(
            "[[proyecto]]\nrepo = \"{}\"\ngestion = \"{}\"\n",
            repo.display(),
            gestion.display()
        ),
    )
    .unwrap();
    std::env::set_var("AGENT_RELAY_DIR", &casa);
    let log = tmp.path().join("argv.log");
    let fake = tmp.path().join("grok");
    fs::write(
        &fake,
        format!(
            r#"#!/bin/sh
for a in "$@"; do echo "$a"; done > "{}.part"
mv "{}.part" "{}"
exec sleep 60
"#,
            log.display(),
            log.display(),
            log.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    std::env::set_var(
        "PATH",
        format!(
            "{}:{}",
            tmp.path().display(),
            std::env::var("PATH").unwrap()
        ),
    );
    let hooks = tmp.path().join("hooks");
    fs::create_dir_all(&hooks).unwrap();
    std::env::set_var("GROK_HOME", tmp.path());
    fs::write(
        inbox.join(".pm-sessions.json"),
        r#"{"PM-a":{"harness":"grok","id":"0190aaaa-bbbb-4ccc-dddd-eeeeeeeeeeee"}}"#,
    )
    .unwrap();
    fs::create_dir_all(gestion.join(".agent-relay")).unwrap();
    fs::write(
        gestion.join(".agent-relay/proyecto.toml"),
        "[roles.po]\nbuzon = \"claude\"\n",
    )
    .unwrap();
    fs::create_dir_all(gestion.join("focus").join("lines")).unwrap();
    fs::write(
        gestion.join("focus").join("PROJECT.md"),
        "# Focus of project DEMO\n\n**Level:** project\n**State:** active\n\n## Objective\n\n> objetivo centinela del proyecto\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n| D-1 | objective | project | instrucción centinela del proyecto | 2026-12-09 | — | in force |\n",
    )
    .unwrap();
    fs::write(
        gestion.join("focus").join("lines").join("centinela.md"),
        "# Focus of line centinela\n\n**Level:** line\n**State:** active\n**PM:** PM-a\n\n## Objective\n\n> CONTENIDO-DE-LINEA-CENTINELA\n",
    )
    .unwrap();
    fs::write(
        inbox.join("PM-a.md"),
        "# Inbox of PM-a\n\n\
         Messages to PM-a. Read the unread ones, act, then `relay inbox ack`. Never edit other rows.\n\n\
         | Id | From | Sent | Message | Read |\n|---|---|---|---|---|\n\
         | M-9 | claude | 2026-12-17 10:00 +0000 | [encargo] prueba grok | unread |\n",
    )
    .unwrap();
    let out = Command::new(relay_bin())
        .args(["despertar", &inbox.to_string_lossy(), "PM-a"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let wakes = fs::read_to_string(inbox.join(".wakes.log")).unwrap_or_default();
    assert!(
        wakes.contains("woke 0190aaaa-bbbb-4ccc-dddd-eeeeeeeeeeee for M-9"),
        "wakes log must record delivery, stdout was {}",
        String::from_utf8_lossy(&out.stdout)
    );
    // The fake grok publishes the whole argv with a rename, so the log is
    // either absent or complete: wait for it, then read once. 30 s bounds a
    // loaded machine; the fake grok sleeps 60 s so the pid checks below still
    // see it alive.
    let deadline = Instant::now() + Duration::from_secs(30);
    while !log.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    let argv = fs::read_to_string(&log).unwrap_or_default();
    assert!(argv.contains("--resume"));
    assert!(argv.contains("0190aaaa-bbbb-4ccc-dddd-eeeeeeeeeeee"));
    assert!(argv.contains("composer-2.5"));
    assert!(argv.contains("[encargo]"));
    assert!(
        !argv.contains("CONTENIDO-DE-LINEA-CENTINELA"),
        "el texto al despertar no trae el nivel de línea:\n{argv}"
    );
    assert!(
        argv.contains("instrucción centinela del proyecto"),
        "el texto al despertar trae el foco del proyecto:\n{argv}"
    );
    let ancla = Command::new(relay_bin())
        .args(["ancla", &gestion.to_string_lossy()])
        .env("AGENT_RELAY_BUZON", "PM-a")
        .env_remove("AGENT_RELAY_GESTION")
        .env_remove("GESTION")
        .env_remove("PM_LINE")
        .output()
        .unwrap();
    let ancla_txt = String::from_utf8_lossy(&ancla.stdout).trim().to_string();
    assert!(
        ancla.status.success(),
        "relay ancla sobre la misma gestión: {}",
        String::from_utf8_lossy(&ancla.stderr)
    );
    assert!(
        argv.contains(&ancla_txt),
        "el texto al despertar es el que entrega relay ancla:\n--- ancla ---\n{ancla_txt}\n--- argv ---\n{argv}"
    );
    assert_eq!(
        argv.matches("[pendientes]").count(),
        1,
        "el bloque de pendientes va una sola vez, dentro del ancla:\n{argv}"
    );
    let pid_file = inbox
        .join(".despertar")
        .join("0190aaaa-bbbb-4ccc-dddd-eeeeeeeeeeee.pid");
    assert!(pid_file.exists());
    assert!(
        relay_harness::despertar_grok::ocupada_por_pid(
            &inbox,
            "0190aaaa-bbbb-4ccc-dddd-eeeeeeeeeeee"
        ),
        "pid file must mean ocupada while grok runs"
    );
}
