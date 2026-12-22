//! INSTALAR-UN-COMANDO: `install.sh` at the repo root, driven against a
//! fake release served from a local folder with a temporary HOME. The
//! machine's real HOME, shell rc files and install are never touched:
//! `uname` is stubbed through PATH so the package name is deterministic.
//!
//! Fixture names are invented; the shape mirrors a real release asset.

#![allow(clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

const PKG: &str = "relay-linux-x86_64.tar.gz";

fn script() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../install.sh")
}

/// A fake `uname` first in PATH: `uname -s` / `uname -m`.
fn fakebin(tmp: &Path, os: &str, arch: &str) -> PathBuf {
    let dir = tmp.join("fakebin");
    std::fs::create_dir_all(&dir).expect("fakebin");
    let stub = dir.join("uname");
    std::fs::write(
        &stub,
        format!("#!/bin/sh\ncase \"${{1:-}}\" in -m) echo {arch};; *) echo {os};; esac\n"),
    )
    .expect("uname stub");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755))
            .expect("chmod stub");
    }
    dir
}

/// Builds the fake release package (real tar.gz, stub binary) into
/// `dir/<pkg>` plus its `.sha256` sidecar.
fn fake_package(dir: &Path, tamper: bool) {
    std::fs::create_dir_all(dir).expect("release dir");
    let stage = dir.join("stage");
    std::fs::create_dir_all(stage.join("bin")).expect("stage bin");
    std::fs::create_dir_all(stage.join("adapters")).expect("stage adapters");
    let relay = stage.join("bin/relay");
    std::fs::write(&relay, "#!/bin/sh\necho \"relay 0.0.0-test\"\n").expect("stub relay");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&relay, std::fs::Permissions::from_mode(0o755))
            .expect("chmod relay");
    }
    std::fs::write(stage.join("SKILL.md"), "# demo skill\n").expect("SKILL.md");
    std::fs::write(stage.join("LICENSE"), "MIT\n").expect("LICENSE");
    std::fs::write(stage.join("adapters/nota.md"), "demo\n").expect("adapter");
    let pkg = dir.join(PKG);
    let status = Command::new("tar")
        .args(["-czf"])
        .arg(&pkg)
        .arg("-C")
        .arg(&stage)
        .arg(".")
        .status()
        .expect("tar");
    assert!(status.success(), "tar failed");
    let bytes = std::fs::read(&pkg).expect("package bytes");
    let digest = if tamper {
        "0".repeat(64)
    } else {
        relay_dist::stored_zip::sha256_hex(&bytes)
    };
    std::fs::write(
        dir.join(format!("{PKG}.sha256")),
        format!("{digest}  {PKG}\n"),
    )
    .expect("sidecar");
}

/// Runs `sh install.sh` (or a truncated copy) with a temp HOME and a
/// PATH made of `fakebin` + the real PATH. Returns (code, stdout, stderr).
fn correr(
    tmp: &Path,
    home: &Path,
    base: &Path,
    os: &str,
    arch: &str,
    version: Option<&str>,
    truncar: bool,
) -> (i32, String, String) {
    let bin = fakebin(tmp, os, arch);
    std::fs::create_dir_all(tmp.join("tmpdir")).expect("tmpdir");
    let real_path = std::env::var("PATH").unwrap_or_default();
    let mut cmd = Command::new("sh");
    if truncar {
        let texto = std::fs::read_to_string(script()).expect("script");
        let corte = texto.len() / 2;
        let parcial = tmp.join("install-cortado.sh");
        std::fs::write(&parcial, &texto[..corte]).expect("partial script");
        cmd.arg(&parcial);
    } else {
        cmd.arg(script());
    }
    cmd.env("HOME", home)
        .env("PATH", format!("{}:{real_path}", bin.display()))
        .env("RELAY_RELEASE_BASE", format!("file://{}", base.display()))
        .env("TMPDIR", tmp.join("tmpdir"));
    if let Some(v) = version {
        cmd.env("RELAY_VERSION", v);
    }
    let out = cmd.output().expect("run sh");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn layout(tmp: &Path) -> (PathBuf, PathBuf) {
    let home = tmp.join("home");
    let base = tmp.join("release");
    (home, base)
}

#[cfg(unix)]
#[test]
fn install_sh_installs_the_package_and_links_relay() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (home, base) = layout(tmp.path());
    fake_package(&base.join("latest/download"), false);

    let (code, out, err) = correr(tmp.path(), &home, &base, "Linux", "x86_64", None, false);
    assert_eq!(code, 0, "{out} {err}");

    let skill = home.join(".agents/skills/agent-relay");
    assert!(skill.join("SKILL.md").is_file(), "skill installed");
    assert!(skill.join("bin/relay").is_file(), "binary installed");
    let entry = home.join(".local/bin/relay");
    assert_eq!(
        std::fs::read_link(&entry).expect("entry link"),
        skill.join("bin/relay")
    );
    let version = Command::new(&entry)
        .arg("--version")
        .output()
        .expect("relay --version");
    assert!(version.status.success());
    assert!(
        String::from_utf8_lossy(&version.stdout).contains("0.0.0-test"),
        "linked relay answers"
    );
    assert!(out.contains("Next step: relay setup"), "{out}");
}

#[cfg(unix)]
#[test]
fn install_sh_rejects_a_tampered_checksum_without_touching_home() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (home, base) = layout(tmp.path());
    fake_package(&base.join("latest/download"), true);

    let (code, _out, err) = correr(tmp.path(), &home, &base, "Linux", "x86_64", None, false);
    assert_ne!(code, 0, "tampered checksum must fail");
    assert!(err.contains("checksum mismatch"), "{err}");
    assert!(
        !home.join(".agents/skills/agent-relay").exists(),
        "nothing installed on checksum failure"
    );
}

#[cfg(unix)]
#[test]
fn install_sh_truncated_download_executes_nothing() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (home, base) = layout(tmp.path());
    fake_package(&base.join("latest/download"), false);

    let (code, _out, _err) = correr(tmp.path(), &home, &base, "Linux", "x86_64", None, true);
    assert_ne!(code, 0, "a cut script must not run");
    assert!(!home.exists(), "a cut script writes nothing");
}

#[cfg(unix)]
#[test]
fn install_sh_rejects_an_unsupported_platform_before_writing() {
    for (os, arch) in [("FreeBSD", "x86_64"), ("Linux", "aarch64")] {
        let tmp = tempfile::tempdir().expect("tempdir");
        let (home, base) = layout(tmp.path());
        fake_package(&base.join("latest/download"), false);

        let (code, _out, err) = correr(tmp.path(), &home, &base, os, arch, None, false);
        assert_ne!(code, 0, "{os}/{arch} must be rejected");
        assert!(
            err.contains("unsupported") || err.contains("no package"),
            "{err}"
        );
        assert!(!home.exists(), "{os}/{arch}: nothing written");
    }
}

#[cfg(unix)]
#[test]
fn install_sh_leaves_a_git_clone_untouched() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (home, base) = layout(tmp.path());
    fake_package(&base.join("latest/download"), false);
    let skill = home.join(".agents/skills/agent-relay");
    std::fs::create_dir_all(skill.join(".git")).expect("clone .git");
    std::fs::write(skill.join("marca.txt"), "del clone\n").expect("clone marker");

    let (code, _out, err) = correr(tmp.path(), &home, &base, "Linux", "x86_64", None, false);
    assert_ne!(code, 0, "a git clone must be refused");
    assert!(err.contains("git checkout"), "{err}");
    assert_eq!(
        std::fs::read_to_string(skill.join("marca.txt")).expect("clone intact"),
        "del clone\n"
    );
}

#[cfg(unix)]
#[test]
fn install_sh_second_run_points_at_relay_update() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (home, base) = layout(tmp.path());
    fake_package(&base.join("latest/download"), false);

    let (code, _out, err) = correr(tmp.path(), &home, &base, "Linux", "x86_64", None, false);
    assert_eq!(code, 0, "{err}");
    let (code, _out, err) = correr(tmp.path(), &home, &base, "Linux", "x86_64", None, false);
    assert_eq!(code, 0, "second run succeeds without changes: {err}");
    assert!(err.contains("relay update"), "{err}");
    assert!(
        home.join(".agents/skills/agent-relay/bin/relay").is_file(),
        "the package install is untouched"
    );
}

#[cfg(unix)]
#[test]
fn install_sh_prints_the_missing_path_line_and_the_next_step() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (home, base) = layout(tmp.path());
    fake_package(&base.join("latest/download"), false);

    let (code, out, err) = correr(tmp.path(), &home, &base, "Linux", "x86_64", None, false);
    assert_eq!(code, 0, "{out} {err}");
    let esperado = format!("export PATH=\"{}/.local/bin:$PATH\"", home.display());
    assert!(err.contains(&esperado), "exact PATH line in {err:?}");
    assert!(out.trim_end().ends_with("Next step: relay setup"), "{out}");
    assert!(
        !home.join(".bashrc").exists() && !home.join(".zshrc").exists(),
        "no shell rc file is edited"
    );
}

#[cfg(unix)]
#[test]
fn install_sh_honors_the_relay_version_pin() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (home, base) = layout(tmp.path());
    fake_package(&base.join("download/v9.9.9"), false);

    let (code, out, err) = correr(
        tmp.path(),
        &home,
        &base,
        "Linux",
        "x86_64",
        Some("9.9.9"),
        false,
    );
    assert_eq!(code, 0, "{out} {err}");
    assert!(
        home.join(".agents/skills/agent-relay/SKILL.md").is_file(),
        "the pinned version installed"
    );
}

#[cfg(unix)]
#[test]
fn install_sh_reinstalls_with_the_old_link_dangling() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (home, base) = layout(tmp.path());
    fake_package(&base.join("latest/download"), false);
    let nueva = home.join(".agents/skills/agent-relay");
    let vieja = home.join(".agents/skills/scrum-kanban-agents");
    std::fs::create_dir_all(vieja.parent().expect("parent")).expect("skills base");
    std::os::unix::fs::symlink(&nueva, &vieja).expect("dangling old link");

    let (code, out, err) = correr(tmp.path(), &home, &base, "Linux", "x86_64", None, false);
    assert_eq!(code, 0, "{out} {err}");
    assert_eq!(
        std::fs::read_to_string(vieja.join("SKILL.md")).expect("old name resolves"),
        "# demo skill\n"
    );
    assert!(
        std::fs::read_to_string(nueva.join("SKILL.md")).is_ok(),
        "new name resolves"
    );
}
