//! WIN-INSTALAR-PS1: `install.ps1` at the repo root.
//!
//! On any platform: the script never calls `exit` (with `iex` that would
//! close the user's terminal), its last line invokes its one function,
//! the Windows guards are present before anything is downloaded, and
//! `install.sh` under a Windows `uname` prints the PowerShell line.
//!
//! On Windows only: `install.ps1` driven against a fake release served
//! from a local folder (`RELAY_RELEASE_BASE=file://...`) with a temporary
//! user profile and the PATH change skipped, so the real profile, PATH
//! and install are never touched. The fake `bin/relay.exe` is a copy of a
//! System32 tool that answers `--version` (tar.exe, else curl.exe).

#![allow(clippy::expect_used)]

use std::path::{Path, PathBuf};

const PKG: &str = "relay-windows-x86_64.tar.gz";
const PS1_URL: &str =
    "irm https://github.com/mcalza96/agent-relay/releases/latest/download/install.ps1 | iex";

fn ps1() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../install.ps1")
}

fn ps1_text() -> String {
    std::fs::read_to_string(ps1()).expect("install.ps1")
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

// ---------------------------------------------------------------------
// Cross-platform checks
// ---------------------------------------------------------------------

#[test]
fn install_ps1_never_calls_exit_and_invokes_its_function_last() {
    let text = ps1_text();
    // Word-token check: `ExitCode` (the Start-Process property) is fine,
    // the standalone `exit` statement is not.
    let calls_exit = text
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .any(|token| token == "exit");
    assert!(
        !calls_exit,
        "install.ps1 must throw instead of calling exit (iex would close the terminal)"
    );
    assert!(
        text.contains("function Install-AgentRelay"),
        "everything lives in Install-AgentRelay"
    );
    let last_line = text
        .lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .expect("last line");
    assert_eq!(last_line, "Install-AgentRelay");
}

#[test]
fn install_ps1_checks_architecture_before_writing() {
    let text = ps1_text();
    let arch = text.find("PROCESSOR_ARCHITEW6432").expect("arch check");
    let download = text.find("Get-ReleaseFile $url").expect("download call");
    assert!(text.contains("only x86_64 is published"), "arch refusal");
    assert!(
        arch < download,
        "architecture is rejected before the download"
    );
}

#[test]
fn install_ps1_requires_git_for_windows_before_writing() {
    let text = ps1_text();
    let winget = text.find("winget install Git.Git").expect("winget hint");
    let download = text.find("Get-ReleaseFile $url").expect("download call");
    assert!(
        text.contains("AGENT_RELAY_SH"),
        "mirrors relay's own sh lookup"
    );
    assert!(
        text.contains("Git for Windows is required"),
        "names the requirement"
    );
    assert!(winget < download, "git is required before the download");
}

#[test]
fn install_ps1_verifies_checksum_before_touching_the_destination() {
    let text = ps1_text();
    let mismatch = text.find("checksum mismatch").expect("checksum refusal");
    let swap = text
        .find("Move-Item -LiteralPath $stage")
        .expect("install move");
    assert!(text.contains("Get-FileHash"), "hashes with Get-FileHash");
    assert!(
        text.contains("'$pkg.sha256'") || text.contains("$pkg.sha256"),
        "sidecar"
    );
    assert!(
        text.contains("if ($sidecar)"),
        "empty sidecar is guarded before Trim and reports a mismatch"
    );
    assert!(mismatch < swap, "checksum verified before the swap");
}

#[test]
fn install_ps1_adds_bin_to_the_user_path_once_unless_skipped() {
    let text = ps1_text();
    assert!(text.contains("RELAY_SKIP_PATH_UPDATE"), "opt-out variable");
    assert!(
        text.contains("GetEnvironmentVariable('Path', 'User')"),
        "reads the user PATH"
    );
    assert!(
        text.contains("SetEnvironmentVariable('Path', $newUserPath, 'User')"),
        "writes the user PATH without administrator rights"
    );
    assert!(
        text.contains("already on your user PATH"),
        "informs when present"
    );
    assert!(text.contains("$env:Path ="), "also updates this session");
}

#[test]
fn install_ps1_guards_a_git_clone_and_restores_a_previous_install() {
    let text = ps1_text();
    assert!(text.contains("'.git'"), "clone guard");
    assert!(text.contains("leaving it untouched"), "says so");
    assert!(text.contains(".anterior"), "previous install kept aside");
    assert!(
        text.contains("left intact"),
        "in-use failure leaves it intact"
    );
    assert!(text.contains("was restored"), "mid-way failure restores it");
    assert!(
        text.contains("could not be restored and was left at $backup"),
        "failed restore says so and names the .anterior folder"
    );
    assert!(
        text.contains("there was no previous installation"),
        "fresh install failure says there was no previous installation"
    );
}

#[test]
fn install_ps1_accepts_install_sh_variables_and_prints_next_step() {
    let text = ps1_text();
    assert!(text.contains(PKG), "windows package name");
    assert!(
        text.contains("RELAY_VERSION"),
        "version pin like install.sh"
    );
    assert!(text.contains("RELAY_RELEASE_BASE"), "release base override");
    assert!(text.contains("Next step: relay setup"), "final step");
    assert!(
        text.contains("System32\\tar.exe"),
        "uses the tar that ships with Windows by its full path"
    );
    assert!(
        text.contains("Invoke-Checked $tarExe"),
        "extraction runs the full tar path, never a bare tar from PATH"
    );
    assert!(
        !text.contains("Get-Command tar") && !text.contains("Invoke-Checked 'tar'"),
        "no bare tar lookup or invocation"
    );
}

/// `install.sh` under a Windows-flavoured `uname` (Git Bash) must print
/// the PowerShell line instead of refusing the platform outright.
#[cfg(unix)]
#[test]
fn install_sh_on_a_windows_uname_prints_the_powershell_line() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    let fakebin = tmp.path().join("fakebin");
    std::fs::create_dir_all(&fakebin).expect("fakebin");
    let stub = fakebin.join("uname");
    std::fs::write(
        &stub,
        "#!/bin/sh\ncase \"${1:-}\" in -m) echo x86_64;; *) echo MINGW64_NT-10.0-22631;; esac\n",
    )
    .expect("uname stub");
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755))
            .expect("chmod stub");
    }
    let real_path = std::env::var("PATH").unwrap_or_default();
    let out = std::process::Command::new("sh")
        .arg(repo_root().join("install.sh"))
        .env("HOME", &home)
        .env("PATH", format!("{}:{real_path}", fakebin.display()))
        .output()
        .expect("run install.sh");
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        !out.status.success(),
        "windows sh install refuses: {combined}"
    );
    assert!(
        combined.contains(PS1_URL),
        "prints the PowerShell line: {combined}"
    );
    assert!(
        !home.join(".agents").exists(),
        "nothing written on the windows refusal"
    );
}

#[test]
fn install_docs_and_release_publish_the_windows_line() {
    let readme = std::fs::read_to_string(repo_root().join("README.md")).expect("README");
    assert!(readme.contains(PS1_URL), "README shows the windows line");
    assert!(
        readme.contains("Windows on `x86_64` is experimental"),
        "README marks windows experimental"
    );
    assert!(
        readme.contains("adds the skill's `bin` folder to your user `PATH`"),
        "README says Windows adds bin to PATH instead of linking into ~/.local/bin"
    );
    let release = std::fs::read_to_string(repo_root().join(".github/workflows/release.yml"))
        .expect("release.yml");
    assert!(
        release.matches("install.ps1").count() >= 2,
        "release publishes install.ps1 (artifact + release asset)"
    );
}

// ---------------------------------------------------------------------
// Windows-only behavioural checks (temp profile, PATH change skipped)
// ---------------------------------------------------------------------

#[cfg(windows)]
fn system32() -> PathBuf {
    let root = std::env::var("SystemRoot").expect("SystemRoot");
    PathBuf::from(root).join("System32")
}

#[cfg(windows)]
fn powershell() -> PathBuf {
    system32()
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe")
}

/// A real System32 tool that exits 0 on `--version`, standing in for the
/// release binary inside the fake package.
#[cfg(windows)]
fn stub_exe() -> PathBuf {
    for name in ["tar.exe", "curl.exe"] {
        let candidate = system32().join(name);
        if candidate.is_file() {
            return candidate;
        }
    }
    panic!("no System32 stub tool (tar.exe/curl.exe) to fake relay.exe");
}

/// `dir/<pkg>` plus sidecar, for the layout under `dir`. `broken` writes
/// a non-executable `relay.exe` (the midway-failure case).
#[cfg(windows)]
fn fake_package(dir: &Path, marker: &str, tamper: bool, broken: bool) {
    std::fs::create_dir_all(dir).expect("release dir");
    let stage = dir.join("stage");
    std::fs::create_dir_all(stage.join("bin")).expect("stage bin");
    if broken {
        std::fs::write(stage.join("bin/relay.exe"), b"not a program").expect("broken exe");
    } else {
        std::fs::copy(stub_exe(), stage.join("bin/relay.exe")).expect("stub exe");
    }
    std::fs::write(stage.join("MARKER.txt"), marker).expect("marker");
    std::fs::write(stage.join("SKILL.md"), "# demo skill\n").expect("SKILL.md");
    let pkg = dir.join(PKG);
    let status = std::process::Command::new("tar")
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
        format!("{digest}  {PKG}\r\n"),
    )
    .expect("sidecar");
}

#[cfg(windows)]
fn decode(bytes: &[u8]) -> String {
    // powershell.exe may write UTF-16LE when its output is redirected.
    let zeros = bytes.iter().skip(1).step_by(2).filter(|b| **b == 0).count();
    if bytes.len() >= 4 && zeros * 2 > bytes.len() / 2 {
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

/// Runs `install.ps1` with a temp profile and the PATH change skipped.
/// Returns (code, stdout, stderr).
#[cfg(windows)]
fn correr(
    tmp: &Path,
    profile: &Path,
    base: &Path,
    version: Option<&str>,
    path_override: Option<&str>,
) -> (i32, String, String) {
    let session_tmp = tmp.join("session-tmp");
    std::fs::create_dir_all(&session_tmp).expect("session tmp");
    let base_url = format!("file://{}", base.display().to_string().replace('\\', "/"));
    let mut cmd = std::process::Command::new(powershell());
    cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(ps1())
        .env("USERPROFILE", profile)
        .env("TEMP", &session_tmp)
        .env("TMP", &session_tmp)
        .env("RELAY_RELEASE_BASE", &base_url)
        .env("RELAY_SKIP_PATH_UPDATE", "1")
        .env_remove("AGENT_RELAY_SH")
        .env_remove("RELAY_VERSION");
    if let Some(v) = version {
        cmd.env("RELAY_VERSION", v);
    }
    if let Some(p) = path_override {
        cmd.env("PATH", p);
    }
    let out = cmd.output().expect("run install.ps1");
    (
        out.status.code().unwrap_or(-1),
        decode(&out.stdout),
        decode(&out.stderr),
    )
}

#[cfg(windows)]
fn skill_dir(profile: &Path) -> PathBuf {
    profile.join(".agents/skills/agent-relay")
}

#[cfg(windows)]
#[test]
fn windows_installer_installs_a_fake_release_in_a_temp_profile() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let profile = tmp.path().join("profile");
    let base = tmp.path().join("release");
    fake_package(&base.join("latest/download"), "fresh\n", false, false);

    let (code, out, err) = correr(tmp.path(), &profile, &base, None, None);
    assert_eq!(code, 0, "{out} {err}");

    let skill = skill_dir(&profile);
    assert!(skill.join("bin/relay.exe").is_file(), "binary installed");
    assert!(skill.join("SKILL.md").is_file(), "skill installed");
    assert_eq!(
        std::fs::read_to_string(skill.join("MARKER.txt")).expect("marker"),
        "fresh\n"
    );
    assert!(out.contains("Next step: relay setup"), "{out}");
}

#[cfg(windows)]
#[test]
fn windows_installer_honors_relay_version_and_prints_next_step() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let profile = tmp.path().join("profile");
    let base = tmp.path().join("release");
    fake_package(&base.join("download/v0.0.0-pin"), "pinned\n", false, false);

    let (code, out, err) = correr(tmp.path(), &profile, &base, Some("v0.0.0-pin"), None);
    assert_eq!(code, 0, "{out} {err}");
    assert_eq!(
        std::fs::read_to_string(skill_dir(&profile).join("MARKER.txt")).expect("marker"),
        "pinned\n",
        "the pinned version was downloaded"
    );
    assert!(out.contains("Next step: relay setup"), "{out}");
}

#[cfg(windows)]
#[test]
fn windows_installer_rejects_a_tampered_checksum_without_writing() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let profile = tmp.path().join("profile");
    let base = tmp.path().join("release");
    fake_package(&base.join("latest/download"), "fresh\n", true, false);

    let (code, _out, err) = correr(tmp.path(), &profile, &base, None, None);
    assert_ne!(code, 0, "tampered checksum must fail");
    assert!(err.contains("checksum mismatch"), "{err}");
    assert!(
        !skill_dir(&profile).exists(),
        "nothing installed on checksum failure"
    );
}

#[cfg(windows)]
#[test]
fn windows_installer_rejects_an_empty_checksum_without_writing() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let profile = tmp.path().join("profile");
    let base = tmp.path().join("release");
    let dir = base.join("latest/download");
    fake_package(&dir, "fresh\n", false, false);
    std::fs::write(dir.join(format!("{PKG}.sha256")), "").expect("empty sidecar");

    let (code, _out, err) = correr(tmp.path(), &profile, &base, None, None);
    assert_ne!(code, 0, "empty checksum must fail");
    assert!(err.contains("checksum mismatch"), "{err}");
    assert!(
        !skill_dir(&profile).exists(),
        "nothing installed on empty checksum"
    );
}

#[cfg(windows)]
#[test]
fn windows_installer_leaves_a_git_clone_untouched() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let profile = tmp.path().join("profile");
    let base = tmp.path().join("release");
    fake_package(&base.join("latest/download"), "fresh\n", false, false);
    let skill = skill_dir(&profile);
    std::fs::create_dir_all(skill.join(".git")).expect("clone .git");
    std::fs::write(skill.join(".git/keep.txt"), "keep\n").expect("keep");
    std::fs::write(skill.join("MARKER.txt"), "clone\n").expect("clone marker");

    let (code, out, err) = correr(tmp.path(), &profile, &base, None, None);
    assert_eq!(code, 0, "{out} {err}");
    assert!(out.contains("git checkout"), "{out}");
    assert_eq!(
        std::fs::read_to_string(skill.join(".git/keep.txt")).expect("keep file"),
        "keep\n",
        "clone left untouched"
    );
    assert_eq!(
        std::fs::read_to_string(skill.join("MARKER.txt")).expect("marker"),
        "clone\n"
    );
}

#[cfg(windows)]
#[test]
fn windows_installer_updates_a_package_install_in_place() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let profile = tmp.path().join("profile");
    let base = tmp.path().join("release");
    fake_package(&base.join("latest/download"), "old\n", false, false);
    let (code, _out, err) = correr(tmp.path(), &profile, &base, None, None);
    assert_eq!(code, 0, "{err}");

    fake_package(&base.join("latest/download"), "new\n", false, false);
    let (code, out, err) = correr(tmp.path(), &profile, &base, None, None);
    assert_eq!(code, 0, "{out} {err}");
    assert_eq!(
        std::fs::read_to_string(skill_dir(&profile).join("MARKER.txt")).expect("marker"),
        "new\n",
        "package install updated whole"
    );
}

#[cfg(windows)]
#[test]
fn windows_installer_midway_failure_keeps_the_previous_install() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let profile = tmp.path().join("profile");
    let base = tmp.path().join("release");
    fake_package(&base.join("latest/download"), "old\n", false, false);
    let (code, _out, err) = correr(tmp.path(), &profile, &base, None, None);
    assert_eq!(code, 0, "{err}");
    let skill = skill_dir(&profile);
    let good_exe_len = std::fs::metadata(skill.join("bin/relay.exe"))
        .expect("old exe")
        .len();

    fake_package(&base.join("latest/download"), "new\n", false, true);
    let (code, _out, err) = correr(tmp.path(), &profile, &base, None, None);
    assert_ne!(code, 0, "a package whose binary does not run must fail");
    assert_eq!(
        std::fs::read_to_string(skill.join("MARKER.txt")).expect("marker"),
        "old\n",
        "previous install kept intact"
    );
    assert_eq!(
        std::fs::metadata(skill.join("bin/relay.exe"))
            .expect("exe still there")
            .len(),
        good_exe_len
    );
}

#[cfg(windows)]
#[test]
fn windows_installer_without_git_fails_with_winget_before_writing() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let profile = tmp.path().join("profile");
    let base = tmp.path().join("release");
    fake_package(&base.join("latest/download"), "fresh\n", false, false);
    // System32 only: tar is there, git and sh are not.
    let path_only_system32 = system32().to_string_lossy().into_owned();

    let (code, _out, err) = correr(tmp.path(), &profile, &base, None, Some(&path_only_system32));
    assert_ne!(code, 0, "missing git must fail");
    assert!(err.contains("winget install Git.Git"), "{err}");
    assert!(
        !skill_dir(&profile).exists(),
        "nothing written before the failure"
    );
}
