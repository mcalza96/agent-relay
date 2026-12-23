//! BUZON-RELAY-NATIVO: `relay skill_al_dia <inbox>` fuses the buzon-relay
//! plugin settings into the owning project natively — a Python argv
//! pointing at the deleted `scripts/relay.py` is rewritten to
//! `<skill>/bin/relay` (and said on stderr), a missing key is added, and
//! unrelated settings survive. Also the plugin version lock: `hooks/`
//! changes only land together with a version bump.

// The installed-skill doubles are `#!/bin/sh` scripts; Windows has no `sh`
// (WIN-CI-BLOQUEANTE).
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

fn git(dir: &Path, args: &[&str]) {
    let salida = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("git runs");
    assert!(
        salida.status.success(),
        "git {args:?} in {}: {}",
        dir.display(),
        String::from_utf8_lossy(&salida.stderr)
    );
}

/// A throwaway installed skill: a clone, at `origin/main`, of a bare remote
/// holding a dummy `bin/relay`. Returns the clone path (the skill dir).
fn skill_clone(base: &Path) -> PathBuf {
    let origin = base.join("origin.git");
    std::fs::create_dir_all(&origin).unwrap();
    git(&origin, &["init", "-q", "--bare", "-b", "main"]);
    let seed = base.join("seed");
    std::fs::create_dir_all(seed.join("bin")).unwrap();
    std::fs::write(seed.join("bin/relay"), "#!/bin/sh\n").unwrap();
    git(&seed, &["init", "-q", "-b", "main"]);
    git(&seed, &["add", "-A"]);
    git(
        &seed,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-qm",
            "skill",
        ],
    );
    git(
        &seed,
        &[
            "remote",
            "add",
            "origin",
            &relay_core::testkit::repo::url_git_local(&origin),
        ],
    );
    git(&seed, &["push", "-q", "origin", "main"]);
    let skill = base.join("skill");
    git(
        base,
        &[
            "clone",
            "-q",
            &origin.to_string_lossy(),
            &skill.to_string_lossy(),
        ],
    );
    // Canonical, as the writer stores it (macOS temp dirs are symlinked).
    std::fs::canonicalize(skill).unwrap()
}

/// A project through the registry: `<base>/casa/proyectos.toml` maps the
/// gestion to the project repo, and `<gestion>/inbox` is the mailbox the
/// command receives. Returns `(project, inbox, casa)`.
fn proyecto(base: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let project = base.join("proyecto");
    let gestion = base.join("gestion");
    let inbox = gestion.join("inbox");
    std::fs::create_dir_all(&inbox).unwrap();
    std::fs::create_dir_all(inbox.join(".relay")).unwrap();
    std::fs::create_dir_all(&project).unwrap();
    let casa = base.join("casa");
    std::fs::create_dir_all(&casa).unwrap();
    std::fs::write(
        casa.join("proyectos.toml"),
        format!(
            "[[proyecto]]\nrepo = '{}'\ngestion = '{}'\n",
            project.display(),
            gestion.display()
        ),
    )
    .unwrap();
    (project, inbox, casa)
}

/// The per-machine settings the plugin keys go to.
fn settings(project: &Path) -> serde_json::Value {
    serde_json::from_str(
        &std::fs::read_to_string(project.join(".claude/settings.local.json")).unwrap(),
    )
    .unwrap()
}

/// The shared settings, which the writer never touches.
fn shared(project: &Path) -> String {
    std::fs::read_to_string(project.join(".claude/settings.json")).unwrap()
}

type Salida = (i32, String, String);

/// Fake `cargo` double at `<base>/cargobin/cargo` (off `PATH`: [`relay_core::entorno::CARGO`]
/// is the seam, so a skill-profile build reaches this script and only
/// this script). Records its argv, one call per line, in
/// `<base>/cargo-llamadas.txt`, then leaves `target/skill/relay` as a real
/// build would: an executable fixture whose `--build-head` prints the
/// `RELAY_BUILD_HEAD` it was built with (same double as the `relay-dist`
/// firma tests). Exits with `codigo_salida` (0 = a successful build;
/// nonzero = a failed one, which the caller must surface as blocked).
/// Returns the script path.
fn doble_cargo(base: &Path, codigo_salida: i32) -> PathBuf {
    let bin = base.join("cargobin/cargo");
    std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
    let llamadas = base.join("cargo-llamadas.txt");
    let guion = format!(
        "#!/bin/sh\necho \"$@\" >> '{llamadas}'\nmkdir -p target/skill\n\
         printf '#!/bin/sh\\n' > target/skill/relay\n\
         printf 'echo %s\\n' \"$RELAY_BUILD_HEAD\" >> target/skill/relay\n\
         chmod +x target/skill/relay\nexit {codigo_salida}\n",
        llamadas = llamadas.display(),
    );
    std::fs::write(&bin, guion).unwrap();
    relay_core::fs::make_executable(&bin).unwrap();
    bin
}

/// Every fake-`cargo` call of this fixture, one argv line per call (empty
/// when the build never ran).
fn llamadas_cargo(base: &Path) -> String {
    std::fs::read_to_string(base.join("cargo-llamadas.txt")).unwrap_or_default()
}

/// `relay skill_al_dia <inbox>` against the throwaway skill, with HOME and
/// the registry pointed at the fixture so nothing real is touched.
/// `codigo_salida` is the fake `cargo`'s exit code (see [`doble_cargo`]).
fn corre(
    skill: &Path,
    casa: &Path,
    inbox: &Path,
    base: &Path,
    cwd: &Path,
    codigo_salida: i32,
) -> Salida {
    let cargo = doble_cargo(base, codigo_salida);
    let mut cmd = relay_core::testkit::bin::relay!();
    cmd.arg("skill_al_dia").arg(inbox).current_dir(cwd);
    cmd.env("AGENT_RELAY_SKILL", skill);
    cmd.env("AGENT_RELAY_DIR", casa);
    cmd.env(relay_core::entorno::CARGO, &cargo);
    cmd.env("HOME", base.join("home"));
    cmd.env(
        "PATH",
        format!(
            "{}:{}",
            base.join("bin").display(),
            std::env::var("PATH").unwrap_or_default()
        ),
    );
    for var in [
        "AGENT_RELAY_GESTION",
        "GESTION",
        "AGENT_RELAY_TEST_REPO",
        "AGENT_RELAY_BUZON",
        "CLAUDE_CODE_SESSION_ID",
    ] {
        cmd.env_remove(var);
    }
    let salida = cmd.output().unwrap();
    (
        salida.status.code().unwrap_or(1),
        String::from_utf8_lossy(&salida.stdout).into_owned(),
        String::from_utf8_lossy(&salida.stderr).into_owned(),
    )
}

#[test]
fn a_broken_python_argv_is_rewritten_to_the_native_binary() {
    let base = tempfile::tempdir().unwrap();
    let skill = skill_clone(base.path());
    let (project, inbox, casa) = proyecto(base.path());
    let missing = base.path().join("agent-relay/scripts/relay.py");
    let dir = project.join(".claude");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("settings.json"),
        format!(
            "{{\"env\": {{\"AGENT_RELAY_RELAY\": \"[\\\"python3.14\\\", \\\"{}\\\"]\", \"OTRA\": \"1\"}}, \
             \"hooks\": {{\"SessionStart\": []}}, \"enabledPlugins\": {{\"otro@market\": true}}}}",
            missing.display()
        ),
    )
    .unwrap();

    let before = shared(&project);
    let (rc, stdout, stderr) = corre(&skill, &casa, &inbox, base.path(), &project, 0);
    assert_eq!(rc, 0, "stdout: {stdout}\nstderr: {stderr}");
    let llamadas = llamadas_cargo(base.path());
    assert_eq!(
        llamadas.lines().count(),
        1,
        "the dummy binary is rebuilt once through the fake cargo (no real cargo child): {llamadas}"
    );
    assert!(
        llamadas.contains("--bin relay") && llamadas.contains("--profile"),
        "{llamadas}"
    );
    let after = settings(&project);
    assert_eq!(
        after["env"]["AGENT_RELAY_RELAY"],
        serde_json::json!(format!("[\"{}\"]", skill.join("bin/relay").display())),
        "the per-machine argv is the native binary, overriding the shared one"
    );
    assert_eq!(
        shared(&project),
        before,
        "the shared settings are never rewritten"
    );
    assert_eq!(after["enabledPlugins"]["buzon-relay@agent-relay"], true);
    assert_eq!(
        after["extraKnownMarketplaces"]["agent-relay"]["source"],
        serde_json::json!({"source": "directory", "path": skill.to_string_lossy()}),
    );
    assert!(
        stderr.contains("corrected AGENT_RELAY_RELAY"),
        "the correction is said on stderr: {stderr}"
    );
}

#[test]
fn a_missing_relay_key_is_added_by_the_installer_path() {
    let base = tempfile::tempdir().unwrap();
    let skill = skill_clone(base.path());
    let (project, inbox, casa) = proyecto(base.path());
    let dir = project.join(".claude");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("settings.json"),
        "{\"env\": {\"OTRA\": \"1\"}, \"hooks\": {\"SessionStart\": []}}",
    )
    .unwrap();

    let before = shared(&project);
    let (rc, stdout, stderr) = corre(&skill, &casa, &inbox, base.path(), &project, 0);
    assert_eq!(rc, 0, "stdout: {stdout}\nstderr: {stderr}");
    let llamadas = llamadas_cargo(base.path());
    assert_eq!(
        llamadas.lines().count(),
        1,
        "the dummy binary is rebuilt once through the fake cargo (no real cargo child): {llamadas}"
    );
    let after = settings(&project);
    assert_eq!(
        after["env"]["AGENT_RELAY_RELAY"],
        serde_json::json!(format!("[\"{}\"]", skill.join("bin/relay").display())),
        "the missing key is added"
    );
    assert_eq!(
        shared(&project),
        before,
        "the shared settings are never rewritten"
    );
}

fn cabeza(skill: &Path) -> String {
    let salida = Command::new("git")
        .arg("-C")
        .arg(skill)
        .args(["rev-parse", "HEAD"])
        .output()
        .expect("git runs");
    String::from_utf8_lossy(&salida.stdout).trim().to_string()
}

/// Installed-binary double at `<skill>/bin/relay` running `guion`.
fn instalar_doble(skill: &Path, guion: &str) {
    let binario = skill.join("bin/relay");
    std::fs::write(&binario, guion).unwrap();
    relay_core::fs::make_executable(&binario).unwrap();
}

/// The blocked-skill warning mark (`warn_blocked`, once per sha).
fn bloqueado(inbox: &Path) -> bool {
    inbox.join(".skill-al-dia-bloqueo").exists()
}

#[test]
fn build_head_answers_without_the_gate() {
    let salida = relay_core::testkit::bin::relay!()
        .arg("--build-head")
        .env_remove("AGENT_RELAY_SKILL")
        .env_remove("AGENT_RELAY_TEST_REPO")
        .env_remove("AGENT_RELAY_GESTION")
        .env_remove("GESTION")
        .output()
        .unwrap();
    assert!(
        salida.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&salida.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&salida.stdout).trim(),
        option_env!("RELAY_BUILD_HEAD").unwrap_or(""),
        "prints the head baked at compile time (empty when built without it)"
    );
}

#[test]
fn a_binary_declaring_head_is_not_recompiled() {
    let base = tempfile::tempdir().unwrap();
    let skill = skill_clone(base.path());
    let (project, inbox, casa) = proyecto(base.path());
    let head = cabeza(&skill);
    instalar_doble(&skill, &format!("#!/bin/sh\necho {head}\n"));
    let (rc, stdout, stderr) = corre(&skill, &casa, &inbox, base.path(), &project, 0);
    assert_eq!(rc, 0, "stdout: {stdout}\nstderr: {stderr}");
    assert!(
        !bloqueado(&inbox),
        "matching --build-head: no recompile attempt"
    );
    assert_eq!(
        llamadas_cargo(base.path()),
        "",
        "matching --build-head: no build at all (not even the fake cargo)"
    );
}

#[test]
fn a_binary_declaring_another_head_is_recompiled() {
    let base = tempfile::tempdir().unwrap();
    let skill = skill_clone(base.path());
    let (project, inbox, casa) = proyecto(base.path());
    let head = cabeza(&skill);
    instalar_doble(&skill, "#!/bin/sh\necho viejo0000\n");
    let (rc, stdout, stderr) = corre(&skill, &casa, &inbox, base.path(), &project, 0);
    assert_eq!(rc, 0, "stdout: {stdout}\nstderr: {stderr}");
    let llamadas = llamadas_cargo(base.path());
    assert_eq!(
        llamadas.lines().count(),
        1,
        "stale --build-head: rebuilt once through the fake cargo, no real cargo child: {llamadas}"
    );
    assert!(
        llamadas.contains("--bin relay") && llamadas.contains("--profile"),
        "{llamadas}"
    );
    let instalado = std::fs::read_to_string(skill.join("bin/relay")).unwrap();
    assert!(
        instalado.contains(&head),
        "the fixture binary the fake build left declares the current head: {instalado}"
    );
    assert!(
        !bloqueado(&inbox),
        "a successful fake build publishes cleanly: no blocked mark"
    );
}

#[test]
fn an_old_binary_without_build_head_is_recompiled() {
    let base = tempfile::tempdir().unwrap();
    let skill = skill_clone(base.path());
    let (project, inbox, casa) = proyecto(base.path());
    let head = cabeza(&skill);
    // An old binary answers the unknown flag with a clap error (exit 2).
    instalar_doble(&skill, "#!/bin/sh\nexit 2\n");
    let (rc, stdout, stderr) = corre(&skill, &casa, &inbox, base.path(), &project, 0);
    assert_eq!(rc, 0, "stdout: {stdout}\nstderr: {stderr}");
    let llamadas = llamadas_cargo(base.path());
    assert_eq!(
        llamadas.lines().count(),
        1,
        "no --build-head answer: rebuilt once through the fake cargo, no real cargo child: {llamadas}"
    );
    let instalado = std::fs::read_to_string(skill.join("bin/relay")).unwrap();
    assert!(
        instalado.contains(&head),
        "the fixture binary the fake build left declares the current head: {instalado}"
    );
    assert!(
        !bloqueado(&inbox),
        "a successful fake build publishes cleanly: no blocked mark"
    );
}

#[test]
fn a_failing_build_marks_the_skill_blocked() {
    let base = tempfile::tempdir().unwrap();
    let skill = skill_clone(base.path());
    let (project, inbox, casa) = proyecto(base.path());
    // A stale binary: the freshness gate asks for a recompile, and the
    // fake cargo injected through `RELAY_CARGO` fails (exit 1).
    instalar_doble(&skill, "#!/bin/sh\necho viejo0000\n");
    let (rc, stdout, stderr) = corre(&skill, &casa, &inbox, base.path(), &project, 1);
    assert_eq!(rc, 0, "stdout: {stdout}\nstderr: {stderr}");
    let llamadas = llamadas_cargo(base.path());
    // The build fails, so the binary stays stale and the gate retries the
    // recompile on its next pass: one or more attempts, every one of them
    // through the fake cargo (a real cargo would not record here).
    assert!(
        !llamadas.is_empty()
            && llamadas
                .lines()
                .all(|l| l == "build --profile skill --bin relay"),
        "failing build: attempted only through the fake cargo, no real cargo child: {llamadas}"
    );
    assert!(
        bloqueado(&inbox),
        "a failing build marks the skill blocked for the PO (warn_blocked)"
    );
}

/// `relay recursos slot build -- true` (the cargo shim) against a stale
/// skill; `build_head` set as a skill build sets it for its children.
fn shim(skill: &Path, casa: &Path, base: &Path, cwd: &Path, build_head: bool) -> Salida {
    let cargo = doble_cargo(base, 0);
    let mut cmd = relay_core::testkit::bin::relay!();
    cmd.args(["recursos", "slot", "build", "--", "true"])
        .current_dir(cwd)
        .env("AGENT_RELAY_SKILL", skill)
        .env("AGENT_RELAY_DIR", casa)
        .env(relay_core::entorno::CARGO, &cargo)
        .env("HOME", base.join("home"))
        .env(relay_core::entorno::SLOT_HELD, "skill");
    for var in [
        "AGENT_RELAY_GESTION",
        "GESTION",
        "AGENT_RELAY_TEST_REPO",
        "AGENT_RELAY_BUZON",
        "CLAUDE_CODE_SESSION_ID",
        relay_core::entorno::BUILD_HEAD,
    ] {
        cmd.env_remove(var);
    }
    if build_head {
        cmd.env(relay_core::entorno::BUILD_HEAD, "cualquiera");
    }
    let salida = cmd.output().unwrap();
    (
        salida.status.code().unwrap_or(1),
        String::from_utf8_lossy(&salida.stdout).into_owned(),
        String::from_utf8_lossy(&salida.stderr).into_owned(),
    )
}

/// PUERTA-DENTRO-DE-BUILD: the cargo shim under a skill build never runs
/// the freshness gate. Its ancestor holds the build lock while it publishes,
/// so a second publish from the shim waited on that lock until the build
/// timed out, and the installed skill never advanced.
#[test]
fn the_shim_inside_a_skill_build_skips_the_freshness_gate() {
    let base = tempfile::tempdir().unwrap();
    let skill = skill_clone(base.path());
    let (project, _inbox, casa) = proyecto(base.path());
    instalar_doble(&skill, "#!/bin/sh\necho viejo0000\n");
    let candado = skill.join(".git/relay-bin-build.lock");
    let (rc, stdout, stderr) = shim(&skill, &casa, base.path(), &project, true);
    assert_eq!(rc, 0, "stdout: {stdout}\nstderr: {stderr}");
    assert!(
        !candado.exists(),
        "inside a skill build the shim never reaches publish (build lock untouched)"
    );
    assert_eq!(
        llamadas_cargo(base.path()),
        "",
        "inside a skill build the shim launches no cargo at all"
    );
    // Control: outside a build the same stale skill does go to publish.
    let _ = shim(&skill, &casa, base.path(), &project, false);
    assert!(
        candado.exists(),
        "outside a build the gate recompiles the stale skill"
    );
    let llamadas = llamadas_cargo(base.path());
    assert_eq!(
        llamadas.lines().count(),
        1,
        "outside a build the gate builds once, through the fake cargo (no real cargo child): {llamadas}"
    );
}

/// Plugin version lock (BUZON-RELAY-NATIVO step 3): the marketplace only
/// refreshes the installed cache when the version moves, so `hooks/`
/// changes must land with a bump. Changing `hooks/` without touching
/// `plugin.json` — or the marketplace entry — fails here; the fix is to
/// bump both versions and re-pin the digest below.
#[test]
fn plugin_version_moves_with_hooks() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let plugin: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(
            root.join("adapters/claude/buzon-relay/.claude-plugin/plugin.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let marketplace: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root.join(".claude-plugin/marketplace.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(plugin["version"], "0.3.5");
    assert_eq!(
        marketplace["plugins"][0]["version"], plugin["version"],
        "marketplace and plugin versions move together"
    );

    // FNV-1a 64 over the hooks/ file bytes, filenames sorted.
    let hooks = root.join("adapters/claude/buzon-relay/hooks");
    let mut names: Vec<String> = std::fs::read_dir(&hooks)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_file())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for name in &names {
        for byte in std::fs::read(hooks.join(name)).unwrap() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    assert_eq!(
        hash, 0xfb7f_7d54_c63e_e164,
        "hooks/ changed since 0.3.5: bump plugin.json + marketplace.json and re-pin this digest"
    );
}

/// Skill catalog offering `version` for the buzon-relay plugin.
fn ofrecer_plugin(skill: &Path, version: &str) {
    std::fs::create_dir_all(skill.join(".claude-plugin")).unwrap();
    std::fs::write(
        skill.join(".claude-plugin/marketplace.json"),
        format!(r#"{{"plugins": [{{"name": "buzon-relay", "version": "{version}"}}]}}"#),
    )
    .unwrap();
}

/// `installed_plugins.json` under the fixture HOME: one project row.
fn instalar_registro(base: &Path, project: &Path, version: &str) {
    let file = base.join("home/.claude/plugins/installed_plugins.json");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(
        &file,
        format!(
            r#"{{"version": 2, "plugins": {{"buzon-relay@agent-relay": [{{"scope": "project", "projectPath": "{}", "version": "{version}"}}]}}}}"#,
            project.display()
        ),
    )
    .unwrap();
}

/// Fake `claude` on PATH: records its argv and exits 0. Returns the log.
fn doble_claude(base: &Path) -> PathBuf {
    let bin = base.join("bin/claude");
    std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
    let llamadas = base.join("claude-llamadas.txt");
    std::fs::write(
        &bin,
        format!("#!/bin/sh\necho \"$@\" >> '{}'\n", llamadas.display()),
    )
    .unwrap();
    relay_core::fs::make_executable(&bin).unwrap();
    llamadas
}

#[test]
fn a_stale_installed_plugin_is_updated_and_announced() {
    let base = tempfile::tempdir().unwrap();
    let skill = skill_clone(base.path());
    ofrecer_plugin(&skill, "0.3.2");
    let (project, inbox, casa) = proyecto(base.path());
    instalar_registro(base.path(), &project, "0.3.0");
    let llamadas = doble_claude(base.path());
    let (rc, stdout, stderr) = corre(&skill, &casa, &inbox, base.path(), &project, 0);
    assert_eq!(rc, 0, "stdout: {stdout}\nstderr: {stderr}");
    let llamadas = std::fs::read_to_string(llamadas).unwrap();
    assert!(
        llamadas.contains("plugin update buzon-relay@agent-relay"),
        "{llamadas}"
    );
    assert!(llamadas.contains("--scope project"), "{llamadas}");
    assert!(
        stdout.contains("plugin actualizado de 0.3.0 a 0.3.2: reinicia o recarga los plugins"),
        "{stdout}"
    );
}

#[test]
fn a_matching_plugin_version_runs_nothing() {
    let base = tempfile::tempdir().unwrap();
    let skill = skill_clone(base.path());
    ofrecer_plugin(&skill, "0.3.2");
    let (project, inbox, casa) = proyecto(base.path());
    instalar_registro(base.path(), &project, "0.3.2");
    let llamadas = doble_claude(base.path());
    let (rc, stdout, stderr) = corre(&skill, &casa, &inbox, base.path(), &project, 0);
    assert_eq!(rc, 0, "stdout: {stdout}\nstderr: {stderr}");
    assert!(!llamadas.exists(), "no CLI call for a matching version");
    assert!(!stdout.contains("plugin actualizado"), "{stdout}");
}

/// `relay skill_al_dia <inbox>` against an installed skill still under
/// the pre-rename name at the fixture HOME: no `AGENT_RELAY_SKILL`
/// override, so the folder itself migrates to `agent-relay` and the
/// project configs naming the old path are rewritten. A second run
/// moves nothing and leaves the settings byte-identical.
fn corre_migrando(casa: &Path, inbox: &Path, base: &Path, cwd: &Path) -> Salida {
    let cargo = doble_cargo(base, 0);
    let mut cmd = relay_core::testkit::bin::relay!();
    cmd.arg("skill_al_dia").arg(inbox).current_dir(cwd);
    cmd.env_remove("AGENT_RELAY_SKILL");
    cmd.env("AGENT_RELAY_DIR", casa);
    cmd.env(relay_core::entorno::CARGO, &cargo);
    cmd.env("HOME", base.join("home"));
    cmd.env(
        "PATH",
        format!(
            "{}:{}",
            base.join("bin").display(),
            std::env::var("PATH").unwrap_or_default()
        ),
    );
    for var in [
        "AGENT_RELAY_GESTION",
        "GESTION",
        "AGENT_RELAY_TEST_REPO",
        "AGENT_RELAY_BUZON",
        "CLAUDE_CODE_SESSION_ID",
    ] {
        cmd.env_remove(var);
    }
    let salida = cmd.output().unwrap();
    (
        salida.status.code().unwrap_or(1),
        String::from_utf8_lossy(&salida.stdout).into_owned(),
        String::from_utf8_lossy(&salida.stderr).into_owned(),
    )
}

#[test]
fn a_pre_rename_install_is_migrated_by_skill_al_dia() {
    let base = tempfile::tempdir().unwrap();
    let sembrada = skill_clone(base.path());
    let home = base.path().join("home");
    let vieja = home.join(".agents/skills/scrum-kanban-agents");
    std::fs::create_dir_all(vieja.parent().unwrap()).unwrap();
    std::fs::rename(&sembrada, &vieja).unwrap();
    let nueva = home.join(".agents/skills/agent-relay");
    let (project, inbox, casa) = proyecto(base.path());
    // A project installed under the old name: plugin settings and the
    // harness loader both spell the old path.
    let claude_dir = project.join(".claude");
    std::fs::create_dir_all(&claude_dir).unwrap();
    std::fs::write(
        claude_dir.join("settings.local.json"),
        serde_json::json!({
            "env": {
                "AGENT_RELAY_RELAY": format!("[\"{}/bin/relay\"]", vieja.display()),
                "OTRA": "1",
            },
            "extraKnownMarketplaces": {
                "agent-relay": {"source": {"source": "directory", "path": vieja.to_string_lossy()}},
            },
            "enabledPlugins": {"buzon-relay@agent-relay": true},
        })
        .to_string(),
    )
    .unwrap();
    let loader = project.join(".opencode/lib/scrum.js");
    std::fs::create_dir_all(loader.parent().unwrap()).unwrap();
    std::fs::write(
        &loader,
        "const skill = join(homedir(), \".agents/skills/scrum-kanban-agents\");\n",
    )
    .unwrap();

    let (rc, stdout, stderr) = corre_migrando(&casa, &inbox, base.path(), &project);
    assert_eq!(rc, 0, "stdout: {stdout}\nstderr: {stderr}");
    assert!(nueva.join("bin/relay").is_file(), "the folder moved");
    assert!(
        std::fs::symlink_metadata(&vieja)
            .expect("compat link")
            .file_type()
            .is_symlink()
            && std::fs::read_link(&vieja).expect("compat target") == nueva,
        "the old .agents name stays as a compat link to the new folder: {}",
        vieja.display()
    );
    assert!(
        vieja.join("bin/relay").is_file(),
        "the old path still resolves: {}",
        vieja.display()
    );
    let after = settings(&project);
    let path = after["extraKnownMarketplaces"]["agent-relay"]["source"]["path"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(
        path.ends_with(".agents/skills/agent-relay"),
        "marketplace path moved: {path}"
    );
    let argv = after["env"]["AGENT_RELAY_RELAY"]
        .as_str()
        .unwrap_or_default();
    assert!(
        argv.contains(".agents/skills/agent-relay/bin/relay")
            && !argv.contains("scrum-kanban-agents"),
        "relay argv moved: {argv}"
    );
    assert_eq!(after["env"]["OTRA"], "1", "unrelated settings survive");
    let loader_texto = std::fs::read_to_string(&loader).unwrap();
    assert!(
        loader_texto.contains(".agents/skills/agent-relay"),
        "the loader was rewritten: {loader_texto}"
    );
    assert!(
        stderr.contains("migrada"),
        "the migration is said on stderr: {stderr}"
    );

    // Idempotent: a second run moves nothing, rewrites nothing and
    // rebuilds nothing (the binary already declares the head).
    let settings_antes =
        std::fs::read_to_string(project.join(".claude/settings.local.json")).unwrap();
    let llamadas_antes = llamadas_cargo(base.path()).lines().count();
    let (rc, stdout, stderr) = corre_migrando(&casa, &inbox, base.path(), &project);
    assert_eq!(rc, 0, "stdout: {stdout}\nstderr: {stderr}");
    assert_eq!(
        std::fs::read_to_string(project.join(".claude/settings.local.json")).unwrap(),
        settings_antes,
        "second run leaves the settings identical"
    );
    assert_eq!(
        llamadas_cargo(base.path()).lines().count(),
        llamadas_antes,
        "second run rebuilds nothing"
    );
    assert!(
        nueva.join("bin/relay").is_file()
            && std::fs::read_link(&vieja).expect("compat link after second run") == nueva,
        "second run leaves the compat link untouched"
    );
}
