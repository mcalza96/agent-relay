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

/// Fake `cargo`: records its environment in `<script>.env`, counts its
/// calls in `<script>.count`, waits `espera` seconds (burst overlap), then
/// leaves `target/skill/relay` as a successful build would: an executable
/// double whose `--build-head` prints the `RELAY_BUILD_HEAD` it was built
/// with.
#[cfg(unix)]
fn fake_cargo_env(dir: &Path, espera: u64) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let cargo = dir.join("cargo");
    std::fs::write(
        &cargo,
        format!(
            "#!/bin/sh\n\
             env > \"$0.env\"\n\
             conteo=\"$0.count\"\n\
             n=$(cat \"$conteo\" 2>/dev/null || echo 0)\n\
             echo $((n + 1)) > \"$conteo\"\n\
             sleep {espera}\n\
             mkdir -p target/skill\n\
             printf '#!/bin/sh\\n' > target/skill/relay\n\
             printf 'echo %s\\n' \"$RELAY_BUILD_HEAD\" >> target/skill/relay\n\
             chmod +x target/skill/relay\n\
             exit 0\n"
        ),
    )
    .expect("fake cargo");
    std::fs::set_permissions(&cargo, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    cargo
}

#[cfg(unix)]
fn recorded_env(script: &Path) -> std::collections::BTreeMap<String, String> {
    let texto = std::fs::read_to_string(script.with_extension("env")).expect("env log");
    let mut mapa = std::collections::BTreeMap::new();
    for linea in texto.lines() {
        if let Some((clave, valor)) = linea.split_once('=') {
            mapa.insert(clave.to_string(), valor.to_string());
        }
    }
    mapa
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

#[cfg(unix)]
#[test]
fn compile_con_resources_inyecta_cache_y_shims() {
    let tmp = skill_dir();
    let cache = tmp.path().join("cache");
    std::fs::create_dir_all(tmp.path().join(".agent-relay")).expect("config dir");
    std::fs::write(
        tmp.path().join(".agent-relay/proyecto.toml"),
        format!(
            "[resources.cache]\ndir = \"{}\"\nrequires = \"sh\"\n\
             env = {{ RUSTC_WRAPPER = \"sccache\", SCCACHE_DIR = \"{{dir}}\" }}\n\
             [resources.heavy]\ncommands = [\"cargo build\"]\n",
            cache.display()
        ),
    )
    .expect("proyecto.toml");
    let doble = tmp.path().join("doble");
    std::fs::create_dir_all(&doble).expect("doble dir");
    let cargo = fake_cargo_env(&doble, 0);
    let binario = firma::compile_in(tmp.path(), &cargo, std::time::Duration::from_secs(60))
        .expect("compile con resources");
    assert!(binario.is_file(), "fake cargo leaves its binary");
    let entorno = recorded_env(&cargo);
    assert_eq!(
        entorno.get("RUSTC_WRAPPER").map(String::as_str),
        Some("sccache"),
        "el wrapper declarado llega al build"
    );
    assert_eq!(
        entorno.get("SCCACHE_DIR").map(String::as_str),
        Some(cache.display().to_string().as_str()),
        "el cache declarado se expande en el entorno"
    );
    let path = entorno.get("PATH").expect("PATH registrado");
    let primero = path.split(':').next().expect("PATH no vacío");
    assert!(
        primero.contains("shims"),
        "los shims de ranura van primero en PATH: {primero}"
    );
}

#[cfg(unix)]
#[test]
fn compile_sin_resources_hereda_el_entorno() {
    let tmp = skill_dir();
    let doble = tmp.path().join("doble");
    std::fs::create_dir_all(&doble).expect("doble dir");
    let cargo = fake_cargo_env(&doble, 0);
    let path_antes = std::env::var("PATH").expect("PATH");
    let wrapper_antes = std::env::var("RUSTC_WRAPPER").ok();
    std::env::set_var("RELAY_FIRMA_PRUEBA", "heredado");
    let binario = firma::compile_in(tmp.path(), &cargo, std::time::Duration::from_secs(60))
        .expect("compile sin resources");
    std::env::remove_var("RELAY_FIRMA_PRUEBA");
    assert!(binario.is_file(), "fake cargo leaves its binary");
    let entorno = recorded_env(&cargo);
    assert_eq!(
        entorno.get("PATH").map(String::as_str),
        Some(path_antes.as_str()),
        "sin [resources] el PATH queda igual que hoy"
    );
    assert_eq!(
        entorno.get("RELAY_FIRMA_PRUEBA").map(String::as_str),
        Some("heredado"),
        "sin [resources] se hereda todo"
    );
    assert_eq!(
        entorno.get("RUSTC_WRAPPER").map(String::as_str),
        wrapper_antes.as_deref(),
        "sin [resources] no se inyecta wrapper"
    );
}

#[cfg(unix)]
#[test]
fn publishes_concurrentes_compilan_una_sola_vez() {
    let tmp = skill_dir();
    relay_core::testkit::git::init(tmp.path(), "relay.rs", "fn main() {}\n").expect("init");
    let doble = tmp.path().join("doble");
    std::fs::create_dir_all(&doble).expect("doble dir");
    let cargo = fake_cargo_env(&doble, 2);
    let publica = |skill: std::path::PathBuf, cargo: PathBuf| {
        std::thread::spawn(move || {
            firma::publish_in(&skill, None, &cargo, std::time::Duration::from_secs(60))
        })
    };
    let skill = tmp.path().to_path_buf();
    let primero = publica(skill.clone(), cargo.clone());
    let segundo = publica(skill.clone(), cargo.clone());
    let uno = primero.join().expect("hilo uno").expect("publish uno");
    let dos = segundo.join().expect("hilo dos").expect("publish dos");
    let esperado = skill.join("bin").join("relay");
    assert_eq!(uno.binary, esperado);
    assert_eq!(dos.binary, esperado);
    assert!(esperado.is_file(), "ambos devuelven el binario publicado");
    let conteo = std::fs::read_to_string(doble.join("cargo.count")).expect("count");
    assert_eq!(
        conteo.trim(),
        "1",
        "dos publish concurrentes compilan una sola vez"
    );
}

#[cfg(unix)]
fn git_en(dir: &Path, args: &[&str]) -> String {
    let salida = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .output()
        .expect("git runs");
    assert!(
        salida.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&salida.stderr)
    );
    String::from_utf8_lossy(&salida.stdout).trim().to_string()
}

#[cfg(unix)]
#[test]
fn compile_inyecta_el_head_de_la_skill() {
    let tmp = skill_dir();
    relay_core::testkit::git::init(tmp.path(), "relay.rs", "fn main() {}\n").expect("init");
    let head = git_en(tmp.path(), &["rev-parse", "HEAD"]);
    let doble = tmp.path().join("doble");
    std::fs::create_dir_all(&doble).expect("doble dir");
    let cargo = fake_cargo_env(&doble, 0);
    firma::compile_in(tmp.path(), &cargo, std::time::Duration::from_secs(60))
        .expect("compile con doble");
    let entorno = recorded_env(&cargo);
    assert_eq!(
        entorno.get("RELAY_BUILD_HEAD").map(String::as_str),
        Some(head.as_str()),
        "el build recibe el HEAD de la skill"
    );
}

#[cfg(unix)]
#[test]
fn publish_reusa_si_el_binario_declara_el_head_y_recompila_si_cambia() {
    let tmp = skill_dir();
    relay_core::testkit::git::init(tmp.path(), "relay.rs", "fn main() {}\n").expect("init");
    let skill = tmp.path();
    let doble = skill.join("doble");
    std::fs::create_dir_all(&doble).expect("doble dir");
    let cargo = fake_cargo_env(&doble, 0);
    let conteo = |doble: &Path| {
        std::fs::read_to_string(doble.join("cargo.count"))
            .expect("count")
            .trim()
            .to_string()
    };
    firma::publish_in(skill, None, &cargo, std::time::Duration::from_secs(60))
        .expect("publish uno");
    assert_eq!(conteo(&doble), "1");
    assert_eq!(
        firma::build_head(skill),
        Some(git_en(skill, &["rev-parse", "HEAD"])),
        "el binario publicado declara su head"
    );
    firma::publish_in(skill, None, &cargo, std::time::Duration::from_secs(60))
        .expect("publish dos");
    assert_eq!(conteo(&doble), "1", "mismo head declarado: reusa");
    std::fs::write(skill.join("otro.rs"), "fn otro() {}\n").expect("otro");
    git_en(skill, &["add", "-A"]);
    git_en(skill, &["commit", "-qm", "otro"]);
    firma::publish_in(skill, None, &cargo, std::time::Duration::from_secs(60))
        .expect("publish tres");
    assert_eq!(conteo(&doble), "2", "el head cambió: recompila");
}

#[cfg(unix)]
#[test]
fn publish_recompila_un_binario_viejo_sin_build_head() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = skill_dir();
    relay_core::testkit::git::init(tmp.path(), "relay.rs", "fn main() {}\n").expect("init");
    let skill = tmp.path();
    let bin = skill.join("bin");
    std::fs::create_dir_all(&bin).expect("bin dir");
    let viejo = bin.join("relay");
    std::fs::write(&viejo, "#!/bin/sh\nexit 2\n").expect("binario viejo");
    std::fs::set_permissions(&viejo, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    assert_eq!(
        firma::build_head(skill),
        None,
        "sin --build-head no declara"
    );
    let doble = skill.join("doble");
    std::fs::create_dir_all(&doble).expect("doble dir");
    let cargo = fake_cargo_env(&doble, 0);
    firma::publish_in(skill, None, &cargo, std::time::Duration::from_secs(60))
        .expect("publish recompila");
    let conteo = std::fs::read_to_string(doble.join("cargo.count")).expect("count");
    assert_eq!(conteo.trim(), "1", "el binario viejo no se reusa");
    assert_eq!(
        firma::build_head(skill),
        Some(git_en(skill, &["rev-parse", "HEAD"]))
    );
}

#[cfg(unix)]
#[test]
fn slot_wait_does_not_burn_the_build_timeout() {
    // SKILL-INSTALA-SIN-COLA: a slot wait longer than the limit never cuts
    // the build; the clock runs only from the compilation.
    let tmp = skill_dir();
    let slot_dir = tmp.path().join("slots");
    std::fs::create_dir_all(&slot_dir).expect("slot dir");
    let holder = relay_gate::ranuras::take_slot(
        &slot_dir,
        1,
        std::time::Duration::from_millis(10),
        &mut |_| {},
    )
    .expect("hold slot");
    let shim = tmp.path().join("doble");
    std::fs::create_dir_all(&shim).expect("shim dir");
    let cargo = fake_cargo_env(&shim, 0);
    let skill = tmp.path().to_path_buf();
    let slot = firma::BuildSlot {
        dir: slot_dir,
        limit: 1,
    };
    let child = std::thread::spawn(move || {
        firma::compile_in_with_slot(
            &skill,
            &cargo,
            std::time::Duration::from_secs(1),
            Some(&slot),
        )
    });
    // Longer than the 1 s limit: the wait must not burn it.
    std::thread::sleep(std::time::Duration::from_secs(2));
    drop(holder);
    let binary = child
        .join()
        .expect("thread")
        .expect("compile ok after the wait");
    assert!(binary.is_file(), "fake cargo leaves its binary");
}

#[cfg(unix)]
#[test]
fn timed_out_build_leaves_no_orphans() {
    // SKILL-INSTALA-SIN-COLA: when the limit expires the whole tree dies
    // (also under `nice`), not just the direct child.
    use std::os::unix::fs::PermissionsExt;
    let tmp = skill_dir();
    let cargo = tmp.path().join("cargo");
    std::fs::write(
        &cargo,
        "#!/bin/sh\necho $$ > \"$0.pids\"\nsleep 30 &\necho $! >> \"$0.pids\"\nwait\n",
    )
    .expect("fake cargo");
    std::fs::set_permissions(&cargo, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let err = firma::compile_in(tmp.path(), &cargo, std::time::Duration::from_secs(1))
        .expect_err("hung cargo must time out");
    assert!(
        err.to_string().contains("build timeout:"),
        "unexpected: {err}"
    );
    let pids = std::fs::read_to_string(tmp.path().join("cargo.pids")).expect("pids log");
    for pid in pids.lines().filter_map(|l| l.trim().parse::<u32>().ok()) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let alive = std::process::Command::new("kill")
                .args(["-0", &pid.to_string()])
                .output()
                .is_ok_and(|out| out.status.success());
            assert!(
                !alive || std::time::Instant::now() < deadline,
                "pid {pid} survived the timeout: orphan"
            );
            if !alive {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}

#[cfg(unix)]
#[test]
fn locked_publish_reports_install_in_progress() {
    // SKILL-INSTALA-SIN-COLA: two concurrent installs never compile twice;
    // the second waits on the first or exits with «instalación en curso».
    let tmp = skill_dir();
    relay_core::testkit::git::init(tmp.path(), "relay.rs", "fn main() {}\n").expect("init");
    // Another process holds the lock: this publish cannot start.
    let git_dir = tmp.path().join(".git");
    let lock = std::fs::File::create(git_dir.join("relay-bin-build.lock")).expect("lock file");
    relay_core::fs::try_acquire(&lock).expect("hold lock");
    let shim = tmp.path().join("doble");
    std::fs::create_dir_all(&shim).expect("shim dir");
    let cargo = fake_cargo_env(&shim, 0);
    let start = std::time::Instant::now();
    let err = firma::publish_in(tmp.path(), None, &cargo, std::time::Duration::from_secs(2))
        .expect_err("locked publish must fail");
    assert!(
        err.to_string().contains("instalación en curso"),
        "unexpected: {err}"
    );
    assert!(
        start.elapsed() < std::time::Duration::from_secs(30),
        "the second install waits bounded, not forever"
    );
    assert!(
        !shim.join("cargo.count").exists(),
        "the second install never compiles twice"
    );
}
