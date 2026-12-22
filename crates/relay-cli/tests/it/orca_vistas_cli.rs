//! ORCA-ADAPTER: `relay orca vistas <inbox>` opens one Orca tab per
//! registered session whose harness declares a view, in the app's main
//! checkout, and a second run opens nothing. `orca` is the shared double on
//! `PATH` (a `sh` script: unix only).
#![cfg(unix)]
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::Path;
use std::process::Command;

fn relay_bin() -> std::path::PathBuf {
    std::env::var("CARGO_BIN_EXE_relay")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/debug/relay"))
}

#[test]
fn orca_vistas_opens_one_tab_per_viewable_session_and_is_idempotent() {
    let tmp = tempfile::tempdir().unwrap();
    let bin = tmp.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    let (_, log) = relay_harness::testkit::orca_falso(&bin, false);
    // The fake orca runs each tab's command: the view command must hit a
    // double too, never the machine's real harness (it would attach to the
    // owner's running service).
    let opencode = bin.join("opencode");
    fs::write(&opencode, "#!/bin/sh\nexit 0\n").unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&opencode, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let gestion = tmp.path().join("gestion");
    let inbox = gestion.join("inbox");
    let repo = tmp.path().join("app");
    fs::create_dir_all(&inbox).unwrap();
    fs::create_dir_all(repo.join(".git")).unwrap();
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
    let skill = tmp.path().join("skill");
    fs::create_dir_all(skill.join("adapters/opencode")).unwrap();
    fs::write(
        skill.join("adapters/opencode/adapter.toml"),
        "vista = [\"opencode\", \"-s\", \"{sesion}\"]\n",
    )
    .unwrap();
    fs::create_dir_all(skill.join("adapters/grok")).unwrap();
    fs::write(
        skill.join("adapters/grok/adapter.toml"),
        "ejecutables = [\"grok\"]\n",
    )
    .unwrap();
    fs::write(
        inbox.join(".pm-sessions.json"),
        r#"{"PM-a":{"harness":"opencode","id":"ses_aaa"},"PM-b":{"harness":"","id":"ses_bbb"},"PM-g":{"harness":"grok","id":"0190"}}"#,
    )
    .unwrap();
    let correr = || {
        Command::new(relay_bin())
            .args(["orca", "vistas", &inbox.to_string_lossy()])
            .env(
                "PATH",
                format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
            )
            .env("AGENT_RELAY_DIR", &casa)
            .env("AGENT_RELAY_SKILL", &skill)
            .output()
            .unwrap()
    };
    let primera = correr();
    let texto = String::from_utf8_lossy(&primera.stdout).to_string();
    assert!(
        primera.status.success(),
        "{texto}{}",
        String::from_utf8_lossy(&primera.stderr)
    );
    assert!(texto.contains("PM PM-a: opened"), "{texto}");
    assert!(
        texto.contains("PM PM-b: opened"),
        "the default harness: {texto}"
    );
    assert!(
        texto.contains("PM PM-g: skipped"),
        "grok declares no view: {texto}"
    );
    let argv = fs::read_to_string(&log).unwrap();
    let creados = argv.matches("\ncreate\n").count();
    assert_eq!(creados, 2, "{argv}");
    assert!(argv.contains("opencode -s ses_aaa"), "{argv}");
    assert!(
        argv.contains(&format!("path:{}", repo.display())),
        "main checkout: {argv}"
    );
    assert!(argv.contains("\nPM PM-a\n"), "{argv}");
    let segunda = correr();
    let texto = String::from_utf8_lossy(&segunda.stdout).to_string();
    assert!(segunda.status.success(), "{texto}");
    assert!(texto.contains("PM PM-a: already open"), "{texto}");
    assert!(texto.contains("PM PM-b: already open"), "{texto}");
    let argv = fs::read_to_string(&log).unwrap();
    assert_eq!(argv.matches("\ncreate\n").count(), 2, "no new tab: {argv}");
}
