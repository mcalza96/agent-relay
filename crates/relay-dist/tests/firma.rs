//! Stable signing of the skill binary (RUST-FIRMA-ESTABLE).
//!
//! A fake `codesign` double records its arguments: the install must call it
//! with `--identifier dev.agent-relay.relay` and the configured identity, or
//! `-` (ad-hoc) when none is configured. Without `codesign` or off macOS
//! the install finishes unsigned with a warning (fail-open). The atomic
//! publish never leaves a half-written `bin/relay`: happy path plus a
//! mid-failure case.

#![allow(clippy::expect_used)]

use relay_dist::firma::{self, Signature, AD_HOC_IDENTITY, STABLE_IDENTIFIER};
use std::path::{Path, PathBuf};

fn skill_dir() -> tempfile::TempDir {
    tempfile::tempdir().expect("tempdir")
}

/// Fake `codesign`: appends its argv (one per line) to `<script>.args`.
#[cfg(unix)]
fn fake_codesign(dir: &Path, exit: i32) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let script = dir.join("codesign");
    std::fs::write(
        &script,
        format!("#!/bin/sh\necho \"$@\" >> \"$0.args\"\nexit {exit}\n"),
    )
    .expect("fake codesign");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("chmod fake");
    script
}

#[cfg(unix)]
fn recorded_args(script: &Path) -> String {
    std::fs::read_to_string(script.with_extension("args")).expect("args log")
}

#[test]
fn stable_identifier_is_the_documented_one() {
    assert_eq!(STABLE_IDENTIFIER, "dev.agent-relay.relay");
}

#[cfg(unix)]
#[test]
fn sign_calls_codesign_with_the_configured_identity_and_stable_identifier() {
    let tmp = skill_dir();
    let fake = fake_codesign(tmp.path(), 0);
    let binary = tmp.path().join("relay");
    std::fs::write(&binary, "fake-binary").expect("binary");
    let firma = firma::sign_with(
        &binary,
        Some("Developer ID Application: Owner (TEAMID)"),
        Some(&fake),
        true,
    )
    .expect("sign");
    assert_eq!(
        firma,
        Signature::Signed {
            identity: "Developer ID Application: Owner (TEAMID)".to_string(),
        }
    );
    let args = recorded_args(&fake);
    assert!(
        args.contains("--identifier dev.agent-relay.relay"),
        "stable identifier missing: {args}"
    );
    assert!(
        args.contains("Developer ID Application: Owner (TEAMID)"),
        "configured identity missing: {args}"
    );
    assert!(args.contains("--force"), "not forced: {args}");
}

#[cfg(unix)]
#[test]
fn sign_without_identity_signs_ad_hoc_with_the_stable_identifier() {
    let tmp = skill_dir();
    let binary = tmp.path().join("relay");
    std::fs::write(&binary, "fake-binary").expect("binary");
    for identity in [None, Some(""), Some("   ")] {
        let fake = fake_codesign(tmp.path(), 0);
        let _ = std::fs::remove_file(fake.with_extension("args"));
        let firma = firma::sign_with(&binary, identity, Some(&fake), true).expect("sign");
        assert_eq!(
            firma,
            Signature::Signed {
                identity: AD_HOC_IDENTITY.to_string(),
            },
            "identity {identity:?}"
        );
        let args = recorded_args(&fake);
        assert!(
            args.contains("--identifier dev.agent-relay.relay"),
            "stable identifier missing: {args}"
        );
        assert!(
            args.split_whitespace().any(|a| a == "-") || args.contains(" - "),
            "ad-hoc identity missing: {args}"
        );
    }
}

#[test]
fn sign_without_codesign_finishes_unsigned_with_a_warning() {
    let tmp = skill_dir();
    let binary = tmp.path().join("relay");
    std::fs::write(&binary, "fake-binary").expect("binary");
    let firma = firma::sign_with(&binary, Some("some identity"), None, true).expect("ok");
    match firma {
        Signature::Skipped { reason } => assert!(!reason.is_empty(), "warning missing"),
        Signature::Signed { .. } => panic!("must not sign without codesign"),
    }
}

#[test]
fn sign_off_macos_finishes_unsigned_with_a_warning() {
    let tmp = skill_dir();
    let binary = tmp.path().join("relay");
    std::fs::write(&binary, "fake-binary").expect("binary");
    let firma = firma::sign_with(
        &binary,
        Some("some identity"),
        Some(Path::new("/usr/bin/codesign")),
        false,
    )
    .expect("ok");
    match firma {
        Signature::Skipped { reason } => assert!(!reason.is_empty(), "warning missing"),
        Signature::Signed { .. } => panic!("must not sign off macOS"),
    }
}

#[cfg(unix)]
#[test]
fn sign_failure_is_an_error_not_a_silent_skip() {
    let tmp = skill_dir();
    let fake = fake_codesign(tmp.path(), 1);
    let binary = tmp.path().join("relay");
    std::fs::write(&binary, "fake-binary").expect("binary");
    let err = firma::sign_with(&binary, Some("bad identity"), Some(&fake), true)
        .expect_err("refused identity must fail");
    assert!(err
        .to_string()
        .contains(&binary.to_string_lossy().into_owned()));
}

#[test]
fn install_happy_path_publishes_the_new_binary_atomically() {
    let tmp = skill_dir();
    let skill = tmp.path();
    let source = skill.join("nuevo");
    std::fs::write(&source, "nuevo-binario").expect("source");
    let destino = firma::install(&source, skill).expect("install");
    assert_eq!(destino, skill.join("bin").join("relay"));
    assert_eq!(std::fs::read(&destino).expect("read"), b"nuevo-binario");
    assert!(
        !destino.with_extension("tmp").exists(),
        "temp file left behind"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let modo = std::fs::metadata(&destino)
            .expect("metadata")
            .permissions()
            .mode();
        assert_ne!(modo & 0o111, 0, "installed binary is not executable");
    }
}

#[test]
fn install_mid_failure_leaves_no_half_binary() {
    let tmp = skill_dir();
    let skill = tmp.path();
    let destino = skill.join("bin").join("relay");
    std::fs::create_dir_all(destino.parent().expect("parent")).expect("bin dir");
    std::fs::write(&destino, "viejo-binario").expect("old binary");
    // The build output never arrives: the copy fails before any rename.
    let err = firma::install(&skill.join("no-existe"), skill).expect_err("must fail");
    assert!(err.to_string().contains("install copy:"));
    assert_eq!(
        std::fs::read(&destino).expect("read"),
        b"viejo-binario",
        "previous binary must survive a mid-install failure"
    );
    assert!(
        !destino.with_extension("tmp").exists(),
        "temp file left behind after failure"
    );
}

#[cfg(unix)]
#[test]
fn compile_failure_reports_the_first_stderr_line() {
    let tmp = skill_dir();
    let cargo = tmp.path().join("cargo");
    std::fs::write(
        &cargo,
        "#!/bin/sh\necho 'error: fake build failure' >&2\nexit 101\n",
    )
    .expect("fake cargo");
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&cargo, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let err = firma::compile_in(tmp.path(), &cargo, std::time::Duration::from_secs(30))
        .expect_err("failing cargo must fail");
    assert!(
        err.to_string().contains("error: fake build failure"),
        "unexpected detail: {err}"
    );
}

#[cfg(unix)]
#[test]
fn compile_timeout_kills_the_build() {
    let tmp = skill_dir();
    let cargo = tmp.path().join("cargo");
    std::fs::write(&cargo, "#!/bin/sh\nsleep 30\n").expect("fake cargo");
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&cargo, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let err = firma::compile_in(tmp.path(), &cargo, std::time::Duration::from_secs(1))
        .expect_err("hung cargo must time out");
    assert!(
        err.to_string().contains("build timeout:"),
        "unexpected: {err}"
    );
}

#[test]
fn compile_in_a_missing_skill_dir_fails_fast() {
    let tmp = skill_dir();
    let err = firma::compile_in(
        &tmp.path().join("no-existe"),
        Path::new("cargo"),
        std::time::Duration::from_secs(5),
    )
    .expect_err("missing skill dir must fail");
    assert!(
        err.to_string().contains("not a skill checkout"),
        "unexpected: {err}"
    );
}

#[test]
fn machine_identity_reads_dist_codesign_identity() {
    let tmp = skill_dir();
    std::fs::create_dir_all(tmp.path().join(".agent-relay")).expect("config dir");
    std::fs::write(
        tmp.path().join(".agent-relay/config.toml"),
        "[dist]\ncodesign_identity = \"Developer ID Application: Owner (TEAMID)\"\n",
    )
    .expect("config");
    assert_eq!(
        relay_config::codesign_identity_en(tmp.path()),
        Some("Developer ID Application: Owner (TEAMID)".to_string())
    );
}

#[test]
fn machine_identity_missing_or_blank_means_ad_hoc() {
    let tmp = skill_dir();
    assert_eq!(relay_config::codesign_identity_en(tmp.path()), None);
    std::fs::create_dir_all(tmp.path().join(".agent-relay")).expect("config dir");
    std::fs::write(
        tmp.path().join(".agent-relay/config.toml"),
        "[dist]\ncodesign_identity = \"   \"\n",
    )
    .expect("config");
    assert_eq!(relay_config::codesign_identity_en(tmp.path()), None);
    std::fs::write(
        tmp.path().join(".agent-relay/config.toml"),
        "not toml [[[\n",
    )
    .expect("config");
    assert_eq!(relay_config::codesign_identity_en(tmp.path()), None);
}

#[test]
fn publish_binary_op_rejects_an_empty_skill() {
    let err = firma::atender(&serde_json::json!({"op": "skill.publish_binary"}))
        .expect_err("empty skill must fail");
    assert!(err.contains("skill"));
}
