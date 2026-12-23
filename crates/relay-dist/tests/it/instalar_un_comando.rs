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
    fake_package_con_version(dir, tamper, "0.0.0-test");
}

/// Like [`fake_package`], with the version the stub binary reports, so a
/// test serving several versions can tell which one got installed.
fn fake_package_con_version(dir: &Path, tamper: bool, version: &str) {
    std::fs::create_dir_all(dir).expect("release dir");
    let stage = dir.join("stage");
    std::fs::create_dir_all(stage.join("bin")).expect("stage bin");
    std::fs::create_dir_all(stage.join("adapters")).expect("stage adapters");
    let relay = stage.join("bin/relay");
    std::fs::write(&relay, format!("#!/bin/sh\necho \"relay {version}\"\n")).expect("stub relay");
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
fn install_sh_second_run_recreates_a_missing_entry_link() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (home, base) = layout(tmp.path());
    fake_package(&base.join("latest/download"), false);

    let (code, _out, err) = correr(tmp.path(), &home, &base, "Linux", "x86_64", None, false);
    assert_eq!(code, 0, "{err}");
    let skill = home.join(".agents/skills/agent-relay");
    let entry = home.join(".local/bin/relay");
    std::fs::remove_file(&entry).expect("entry removed as after a cut first run");

    let (code, _out, err) = correr(tmp.path(), &home, &base, "Linux", "x86_64", None, false);
    assert_eq!(code, 0, "second run repairs the link: {err}");
    assert!(err.contains("missing entry link"), "{err}");
    assert!(err.contains("relay update"), "{err}");
    assert_eq!(
        std::fs::read_link(&entry).expect("entry link recreated"),
        skill.join("bin/relay")
    );
    let version = Command::new(&entry)
        .arg("--version")
        .output()
        .expect("relay --version");
    assert!(version.status.success());
    assert!(
        String::from_utf8_lossy(&version.stdout).contains("0.0.0-test"),
        "recreated link answers"
    );
}

#[cfg(unix)]
#[test]
fn install_sh_second_run_replaces_a_broken_entry_link() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (home, base) = layout(tmp.path());
    fake_package(&base.join("latest/download"), false);

    let (code, _out, err) = correr(tmp.path(), &home, &base, "Linux", "x86_64", None, false);
    assert_eq!(code, 0, "{err}");
    let skill = home.join(".agents/skills/agent-relay");
    let entry = home.join(".local/bin/relay");
    std::fs::remove_file(&entry).expect("entry removed");
    std::os::unix::fs::symlink(home.join("no-existe"), &entry).expect("broken entry link");

    let (code, _out, err) = correr(tmp.path(), &home, &base, "Linux", "x86_64", None, false);
    assert_eq!(code, 0, "second run repairs a broken link: {err}");
    assert!(err.contains("broken entry link"), "{err}");
    assert!(err.contains("relay update"), "{err}");
    assert_eq!(
        std::fs::read_link(&entry).expect("entry link replaced"),
        skill.join("bin/relay")
    );
}

#[cfg(unix)]
#[test]
fn install_sh_second_run_leaves_an_entry_pointing_elsewhere_untouched() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (home, base) = layout(tmp.path());
    fake_package(&base.join("latest/download"), false);

    let (code, _out, err) = correr(tmp.path(), &home, &base, "Linux", "x86_64", None, false);
    assert_eq!(code, 0, "{err}");
    let entry = home.join(".local/bin/relay");
    let otro = home.join("otro-relay");
    std::fs::write(&otro, "#!/bin/sh\necho otro\n").expect("other relay");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&otro, std::fs::Permissions::from_mode(0o755))
            .expect("chmod other relay");
    }
    std::fs::remove_file(&entry).expect("entry removed");
    std::os::unix::fs::symlink(&otro, &entry).expect("entry to elsewhere");

    let (code, _out, err) = correr(tmp.path(), &home, &base, "Linux", "x86_64", None, false);
    assert_eq!(code, 0, "{err}");
    assert!(err.contains("leaving it untouched"), "{err}");
    assert!(err.contains("relay update"), "{err}");
    assert_eq!(
        std::fs::read_link(&entry).expect("entry link kept"),
        otro,
        "an entry pointing elsewhere is never replaced"
    );
}

#[cfg(unix)]
#[test]
fn install_sh_signal_cleans_up_and_exits_nonzero() {
    use std::os::unix::process::CommandExt;

    for (sig, expected) in [("INT", 130), ("TERM", 143), ("HUP", 129)] {
        let tmp = tempfile::tempdir().expect("tempdir");
        let (home, base) = layout(tmp.path());
        fake_package(&base.join("latest/download"), false);
        let bin = fakebin(tmp.path(), "Linux", "x86_64");
        let marker = tmp.path().join("curl-started");
        let curl = bin.join("curl");
        std::fs::write(
            &curl,
            format!("#!/bin/sh\ntouch '{}'\nexec sleep 30\n", marker.display()),
        )
        .expect("curl stub");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&curl, std::fs::Permissions::from_mode(0o755))
                .expect("chmod curl stub");
        }
        std::fs::create_dir_all(tmp.path().join("tmpdir")).expect("tmpdir");
        let err_path = tmp.path().join("stderr.txt");
        let err_file = std::fs::File::create(&err_path).expect("stderr file");
        let out_file = std::fs::File::create(tmp.path().join("stdout.txt")).expect("stdout file");
        let real_path = std::env::var("PATH").unwrap_or_default();
        let mut cmd = Command::new("sh");
        cmd.arg(script())
            .env("HOME", &home)
            .env("PATH", format!("{}:{real_path}", bin.display()))
            .env("RELAY_RELEASE_BASE", format!("file://{}", base.display()))
            .env("TMPDIR", tmp.path().join("tmpdir"))
            .stdout(out_file)
            .stderr(err_file)
            .process_group(0);
        let mut child = cmd.spawn().expect("spawn install.sh");

        let matar_grupo = |child: &std::process::Child, cual: &str| {
            let _ = Command::new("kill")
                .arg(cual)
                .arg(format!("-{}", child.id()))
                .status();
        };
        for _ in 0..500 {
            if marker.exists() {
                break;
            }
            if let Some(status) = child.try_wait().expect("poll child") {
                let err = std::fs::read_to_string(&err_path).unwrap_or_default();
                panic!("install.sh exited early ({status}) before {sig}: {err}");
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(marker.exists(), "curl stub started for {sig}");
        matar_grupo(&child, &format!("-{sig}"));

        let mut status = None;
        for _ in 0..500 {
            if let Some(s) = child.try_wait().expect("poll child") {
                status = Some(s);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let Some(status) = status else {
            matar_grupo(&child, "-9");
            panic!("install.sh did not end after {sig}");
        };
        let err = std::fs::read_to_string(&err_path).unwrap_or_default();
        assert_eq!(
            status.code(),
            Some(expected),
            "{sig} must exit nonzero: {err}"
        );
        assert!(
            err.contains("cleaning up"),
            "{sig} cleanup in output: {err}"
        );
        assert!(
            std::fs::read_dir(tmp.path().join("tmpdir"))
                .expect("tmpdir listing")
                .next()
                .is_none(),
            "{sig}: temporary download dir cleaned up"
        );
    }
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
    let vieja = home
        .join(".agents/skills")
        .join(relay_dist::skill::SKILL_NAME_VIEJA);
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

#[cfg(unix)]
#[test]
fn install_sh_falls_back_to_the_most_recent_version_with_a_package_for_this_system() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (home, base) = layout(tmp.path());
    // The latest release carries no package for this system, and the
    // version right below it does not either; v0.2.0 does (and v0.1.0
    // also does, older still).
    std::fs::create_dir_all(base.join("latest/download")).expect("latest without package");
    std::fs::create_dir_all(base.join("download/v0.3.0")).expect("newer without package");
    fake_package_con_version(&base.join("download/v0.2.0"), false, "0.2.0-fake");
    fake_package_con_version(&base.join("download/v0.1.0"), false, "0.1.0-fake");

    let (code, _out, err) = correr(tmp.path(), &home, &base, "Linux", "x86_64", None, false);
    assert_eq!(
        code, 0,
        "fallback installs the older version with a package: {err}"
    );
    assert!(
        err.contains("the latest release has no package for this system"),
        "it says the latest has no package for this system: {err}"
    );
    assert!(
        err.contains("v0.2.0"),
        "it names the version it installs: {err}"
    );
    let instalada = home.join(".agents/skills/agent-relay/bin/relay");
    let salida = Command::new(&instalada)
        .arg("--version")
        .output()
        .expect("installed relay --version");
    assert!(
        String::from_utf8_lossy(&salida.stdout).contains("0.2.0-fake"),
        "the most recent version with a package got installed"
    );
}

#[cfg(unix)]
#[test]
fn install_sh_falls_back_when_latest_has_a_package_without_its_sha256() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (home, base) = layout(tmp.path());
    // The latest release carries the package for this system but not its
    // `.sha256` sidecar, and the version right below it is incomplete the
    // same way; v0.2.0 carries the complete pair (and v0.1.0 also does,
    // older still): package and sidecar are treated as one unit, so the
    // incomplete versions are skipped rather than dying on the sidecar.
    fake_package_con_version(&base.join("latest/download"), false, "latest-fake");
    std::fs::remove_file(base.join("latest/download").join(format!("{PKG}.sha256")))
        .expect("latest without sidecar");
    fake_package_con_version(&base.join("download/v0.3.0"), false, "0.3.0-fake");
    std::fs::remove_file(base.join("download/v0.3.0").join(format!("{PKG}.sha256")))
        .expect("v0.3.0 without sidecar");
    fake_package_con_version(&base.join("download/v0.2.0"), false, "0.2.0-fake");
    fake_package_con_version(&base.join("download/v0.1.0"), false, "0.1.0-fake");

    let (code, _out, err) = correr(tmp.path(), &home, &base, "Linux", "x86_64", None, false);
    assert_eq!(
        code, 0,
        "a latest package without its .sha256 falls back instead of dying: {err}"
    );
    assert!(
        err.contains("the latest release has no package for this system"),
        "it says the latest has no (complete) package for this system: {err}"
    );
    assert!(
        err.contains("v0.2.0"),
        "it names the version it installs: {err}"
    );
    let instalada = home.join(".agents/skills/agent-relay/bin/relay");
    let salida = Command::new(&instalada)
        .arg("--version")
        .output()
        .expect("installed relay --version");
    assert!(
        String::from_utf8_lossy(&salida.stdout).contains("0.2.0-fake"),
        "the most recent version with a complete package got installed"
    );
}

#[cfg(unix)]
#[test]
fn install_sh_pinned_version_without_a_package_fails_without_changing_version() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (home, base) = layout(tmp.path());
    // The pinned version has no package for this system; an older one
    // does, but a pin is never silently swapped for it.
    std::fs::create_dir_all(base.join("download/v9.9.9")).expect("pinned without package");
    fake_package_con_version(&base.join("download/v0.2.0"), false, "0.2.0-fake");

    let (code, _out, err) = correr(
        tmp.path(),
        &home,
        &base,
        "Linux",
        "x86_64",
        Some("9.9.9"),
        false,
    );
    assert_ne!(code, 0, "a pinned version without a package must fail");
    assert!(
        err.contains("RELAY_VERSION") && err.contains("no package for this system"),
        "it explains the pinned version has no package: {err}"
    );
    assert!(
        !home.join(".agents/skills/agent-relay").exists(),
        "nothing was installed"
    );
}

#[cfg(unix)]
#[test]
fn install_sh_fails_when_no_version_has_a_package_for_this_system() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (home, base) = layout(tmp.path());
    std::fs::create_dir_all(base.join("latest/download")).expect("latest without package");
    std::fs::create_dir_all(base.join("download/v0.3.0")).expect("version without package");
    std::fs::create_dir_all(base.join("download/v0.2.0")).expect("older version without package");

    let (code, _out, err) = correr(tmp.path(), &home, &base, "Linux", "x86_64", None, false);
    assert_ne!(code, 0, "with no package anywhere the install must fail");
    assert!(
        err.contains("no published version carries a package for this system"),
        "it says no version carries one: {err}"
    );
    assert!(
        !home.join(".agents/skills/agent-relay").exists(),
        "nothing was installed"
    );
}
