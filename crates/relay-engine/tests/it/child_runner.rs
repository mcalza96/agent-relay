//! The live child runner, plus the `instalar --seco` snapshot of both
//! plist actions.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_engine_base::instalacion::{
    describe, install_plan, plist, self_hosted_para_instalar, LEGACY_LABEL, MOTOR_LABEL,
};
use relay_engine_servicio::child_runner::{ChildRunner, LiveRunner};
use std::path::Path;

#[test]
fn live_runner_reports_exit_code() {
    let mut runner = LiveRunner;
    // The shell comes from `proceso::shell()`: `/bin/sh` does not exist
    // on Windows (os error 3).
    let shell = relay_core::proceso::shell().expect("a shell");
    let done = runner
        .run_pass(
            &[
                shell.to_string_lossy().into_owned(),
                "-c".to_string(),
                "echo out; exit 3".to_string(),
            ],
            30,
        )
        .expect("sh runs");
    assert!((done.code, done.timed_out) == (3, false));
    assert!(done.output.contains("out"), "output: {}", done.output);
}

#[test]
fn live_runner_reports_spawn_failure() {
    let mut runner = LiveRunner;
    let err = runner
        .run_pass(&["/no/such/relay-fake".to_string()], 30)
        .expect_err("missing binary fails");
    assert!(err.contains("did not spawn"), "error: {err}");
}

#[test]
fn live_runner_rejects_empty_argv() {
    let mut runner = LiveRunner;
    let err = runner.run_pass(&[], 30).expect_err("empty argv fails");
    assert!(err.contains("needs argv"), "error: {err}");
}

#[test]
fn install_plan_covers_both_plist_actions() {
    let home = Path::new("/Users/po");
    let plan = install_plan(
        home,
        "/opt/relay/bin/relay",
        "/Users/po/.agent-relay",
        "/usr/bin:/bin",
        "",
        true,
    );
    assert_eq!(plan.len(), 4, "motor in, legacy out");
    let shown: Vec<String> = plan.iter().map(describe).collect();
    let motor = home
        .join("Library")
        .join("LaunchAgents")
        .join(format!("{MOTOR_LABEL}.plist"));
    let legacy = home
        .join("Library")
        .join("LaunchAgents")
        .join(format!("{LEGACY_LABEL}.plist"));
    assert_eq!(
        shown,
        vec![
            format!("write {}", motor.display()),
            format!("load -w {}", motor.display()),
            format!("unload -w {}", legacy.display()),
            format!("remove {}", legacy.display()),
        ]
    );
    // The written text is the rendered motor plist, same shape as before.
    let write_text = plan.iter().find_map(|action| match action {
        relay_engine_base::instalacion::InstallAction::WriteMotor { text, .. } => {
            Some(text.clone())
        }
        _ => None,
    });
    assert_eq!(
        write_text.as_ref().expect("write step"),
        &plist(
            "/opt/relay/bin/relay",
            "/Users/po/.agent-relay",
            "/usr/bin:/bin",
            ""
        )
    );
    assert!(write_text.unwrap().contains(MOTOR_LABEL));
}

/// WIN-SERVICIO: the plist `motor install` writes on macOS is byte for
/// byte the one it wrote before the service spec existed, plus
/// `AbandonProcessGroup` (REINICIO-MOTOR-NO-MATA-DEVS): a motor restart
/// must not kill the devs and watchers the motor spawned.
#[test]
fn plist_is_byte_for_byte_the_old_one() {
    let esperado = concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
        "<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n",
        "<plist version=\"1.0\">\n",
        "<dict>\n",
        "\t<key>Label</key>\n",
        "\t<string>cl.jitdata.relay.motor</string>\n",
        "\t<key>ProgramArguments</key>\n",
        "\t<array>\n",
        "\t\t<string>/opt/relay/bin/relay</string>\n",
        "\t\t<string>motor</string>\n",
        "\t</array>\n",
        "\t<key>EnvironmentVariables</key>\n",
        "\t<dict>\n",
        "\t\t<key>AGENT_RELAY_CASA</key>\n",
        "\t\t<string>/Users/po/.agent-relay</string>\n",
        "\t\t<key>PATH</key>\n",
        "\t\t<string>/usr/bin:/bin</string>\n",
        "\t\t<key>AGENT_RELAY_SELF_HOSTED</key>\n",
        "\t\t<string>/src/app</string>\n",
        "\t</dict>\n",
        "\t<key>KeepAlive</key>\n",
        "\t<true/>\n",
        "\t<key>RunAtLoad</key>\n",
        "\t<true/>\n",
        "\t<key>AbandonProcessGroup</key>\n",
        "\t<true/>\n",
        "</dict>\n",
        "</plist>\n",
    );
    assert_eq!(
        plist(
            "/opt/relay/bin/relay",
            "/Users/po/.agent-relay",
            "/usr/bin:/bin",
            "/src/app"
        ),
        esperado
    );
    let spec = relay_engine_base::instalacion::motor_spec(
        "/opt/relay/bin/relay",
        "/Users/po/.agent-relay",
        "/usr/bin:/bin",
        "/src/app",
    );
    assert_eq!(
        relay_engine_base::instalacion::plist_from_spec(&spec),
        esperado
    );
    assert_eq!(spec.label, MOTOR_LABEL);
    assert_eq!(
        spec.command,
        vec!["/opt/relay/bin/relay".to_string(), "motor".to_string()]
    );
}

/// NOMBRE-2-ENV migration: a motor plist written by an older install
/// (carrying the old `SCRUM_SELF_HOSTED` key) is rewritten by the install
/// plan's write step with the new name, starting from that plist and no
/// `AGENT_RELAY_SELF_HOSTED` in the environment (`None`, as `motor
/// instalar` resolves it), and a second run is byte-identical.
#[test]
fn install_rewrites_old_env_name_in_motor_plist_idempotently() {
    let home = tempfile::tempdir().expect("tempdir");
    let dest = home
        .path()
        .join("Library/LaunchAgents")
        .join(format!("{MOTOR_LABEL}.plist"));
    std::fs::create_dir_all(dest.parent().expect("parent")).expect("mkdir");
    let viejo = plist(
        "/opt/relay/bin/relay",
        "/Users/po/.agent-relay",
        "/usr/bin:/bin",
        "/src/app",
    )
    .replace("AGENT_RELAY_SELF_HOSTED", "SCRUM_SELF_HOSTED");
    assert!(
        viejo.contains("<key>SCRUM_SELF_HOSTED</key>"),
        "fixture carries the old name"
    );
    std::fs::write(&dest, &viejo).expect("fixture");
    // No env var: the value has to come from the installed plist itself.
    let resuelto = self_hosted_para_instalar(home.path(), None);
    assert_eq!(resuelto, "/src/app", "the old plist's value is preserved");
    let plan = install_plan(
        home.path(),
        "/opt/relay/bin/relay",
        "/Users/po/.agent-relay",
        "/usr/bin:/bin",
        &resuelto,
        false,
    );
    let (plan_dest, text) = plan
        .iter()
        .find_map(|action| match action {
            relay_engine_base::instalacion::InstallAction::WriteMotor { dest, text } => {
                Some((dest.clone(), text.clone()))
            }
            _ => None,
        })
        .expect("write step");
    assert_eq!(plan_dest, dest);
    // The write step `relay motor instalar` performs on the plist.
    std::fs::write(&dest, &text).expect("install writes");
    let migrated = std::fs::read_to_string(&dest).expect("read migrated");
    assert!(
        migrated.contains("<key>AGENT_RELAY_SELF_HOSTED</key>\n\t\t<string>/src/app</string>"),
        "{migrated}"
    );
    assert!(!migrated.contains("SCRUM_SELF_HOSTED"), "{migrated}");
    // Second run: still no env var; the resolver now reads the value back
    // from the migrated plist (new name), and the plan is byte-identical.
    let resuelto2 = self_hosted_para_instalar(home.path(), None);
    assert_eq!(resuelto2, "/src/app");
    let plan2 = install_plan(
        home.path(),
        "/opt/relay/bin/relay",
        "/Users/po/.agent-relay",
        "/usr/bin:/bin",
        &resuelto2,
        false,
    );
    let text2 = plan2
        .iter()
        .find_map(|action| match action {
            relay_engine_base::instalacion::InstallAction::WriteMotor { text, .. } => {
                Some(text.clone())
            }
            _ => None,
        })
        .expect("second write step");
    std::fs::write(&dest, &text2).expect("second install writes");
    assert_eq!(
        std::fs::read_to_string(&dest).expect("read second"),
        migrated,
        "idempotent: a second run changes nothing"
    );
}

#[test]
fn install_plan_without_retire_keeps_the_legacy_job() {
    let plan = install_plan(Path::new("/Users/po"), "relay", "casa", "PATH", "", false);
    assert_eq!(plan.len(), 2, "motor only");
    let shown: Vec<String> = plan.iter().map(describe).collect();
    assert!(
        shown.iter().all(|line| !line.contains(LEGACY_LABEL)),
        "{shown:?}"
    );
}
