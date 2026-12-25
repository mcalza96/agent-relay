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
    assert_eq!(destino, relay_core::fs::ruta_programa_instalado(skill));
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
    let destino = relay_core::fs::ruta_programa_instalado(skill);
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
fn publish_rejects_an_empty_skill() {
    let err = firma::publish(std::path::Path::new(""), None).expect_err("empty skill must fail");
    assert!(err.to_string().contains("skill"));
}

#[cfg(unix)]
#[test]
fn compile_ignora_resources_cache_y_no_arranca_su_servidor() {
    let tmp = skill_dir();
    let cache = tmp.path().join("cache-negocio");
    let testigo = tmp.path().join("servidor-arrancado.testigo");
    let testigo_stop = tmp.path().join("servidor-detenido.testigo");
    std::fs::create_dir_all(tmp.path().join(".agent-relay")).expect("config dir");
    std::fs::write(
        tmp.path().join(".agent-relay/proyecto.toml"),
        format!(
            "[resources.cache]\ndir = \"{}\"\nrequires = \"sh\"\n\
             env = {{ RUSTC_WRAPPER = \"sccache-negocio\", RELAY_CACHE_NEGOCIO = \"{{dir}}\" }}\n\
             server = \": > '{}'\"\n\
             server_stop = \": > '{}'\"\n\
             [resources.heavy]\ncommands = [\"cargo build\"]\n",
            cache.display(),
            testigo.display(),
            testigo_stop.display()
        ),
    )
    .expect("proyecto.toml");
    let doble = tmp.path().join("doble");
    std::fs::create_dir_all(&doble).expect("doble dir");
    let cargo = fake_cargo_env(&doble, 0);
    let path_antes = std::env::var("PATH").expect("PATH");
    let binario = firma::compile_in(tmp.path(), &cargo, std::time::Duration::from_secs(60))
        .expect("compile con resources declarados");
    assert!(binario.is_file(), "fake cargo leaves its binary");
    assert!(
        !testigo.exists(),
        "el servidor de la cache compartida no debe arrancar al compilar el skill"
    );
    assert!(
        !testigo_stop.exists(),
        "el servidor de la cache compartida no debe detenerse al compilar el skill"
    );
    assert!(
        !cache.exists(),
        "compilar el skill no debe crear el dir de la cache compartida"
    );
    let entorno = recorded_env(&cargo);
    assert_ne!(
        entorno.get("RUSTC_WRAPPER").map(String::as_str),
        Some("sccache-negocio"),
        "las variables de [resources.cache] no llegan al build"
    );
    assert_eq!(
        entorno.get("RELAY_CACHE_NEGOCIO"),
        None,
        "las variables de [resources.cache] no llegan al build"
    );
    assert_eq!(
        entorno.get("PATH").map(String::as_str),
        Some(path_antes.as_str()),
        "los shims de [resources.heavy] no se anteponen en PATH"
    );
    assert_eq!(
        entorno
            .get(relay_core::entorno::SLOT_HELD)
            .map(String::as_str),
        Some("skill"),
        "SKILL-SIN-RANURA: the shim runs the skill build straight through"
    );
}

/// SKILL-SIN-RANURA: a build past its bound ends with its whole tree; no
/// descendant (a slot waiter, a rustc) outlives the attempt.
#[cfg(unix)]
#[test]
fn a_timed_out_build_ends_its_whole_tree() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = skill_dir();
    let doble = tmp.path().join("doble");
    std::fs::create_dir_all(&doble).expect("doble dir");
    let cargo = doble.join("cargo");
    let pidfile = doble.join("nieto.pid");
    std::fs::write(
        &cargo,
        format!(
            "#!/bin/sh\nsleep 60 &\necho $! > \"{}\"\nwait\n",
            pidfile.display()
        ),
    )
    .expect("fake cargo");
    std::fs::set_permissions(&cargo, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    // 1 s at normal priority: `sin_nice` keeps the fake cargo from
    // starving behind `nice -n 10` on a loaded machine, which is what
    // once forced this bound to 10 s (#1997). The bound still has to
    // land after the grandchild exists; if it fires before `sh` forks
    // it (no pidfile), the attempt retries rather than the test
    // betting once on the schedule.
    firma::sin_nice();
    let mut nieto = None;
    for _ in 0..3 {
        let _ = std::fs::remove_file(&pidfile);
        let err = firma::compile_in(tmp.path(), &cargo, std::time::Duration::from_secs(1))
            .expect_err("past the bound");
        assert!(err.to_string().contains("past"), "{err}");
        if let Ok(texto) = std::fs::read_to_string(&pidfile) {
            nieto = texto.trim().parse::<i32>().ok();
        }
        if nieto.is_some() {
            break;
        }
    }
    let nieto = nieto.expect("the grandchild pid was recorded");
    // The product's own rule: a killed process its new parent has not reaped
    // yet still answers `kill -0`, but it no longer runs.
    let vivo = relay_core::proceso::viva(nieto);
    assert!(!vivo, "the grandchild {nieto} outlived the timeout");
}

#[cfg(unix)]
#[test]
fn compile_hereda_el_entorno_salvo_wrapper_e_incremental() {
    let tmp = skill_dir();
    let doble = tmp.path().join("doble");
    std::fs::create_dir_all(&doble).expect("doble dir");
    let cargo = fake_cargo_env(&doble, 0);
    let path_antes = std::env::var("PATH").expect("PATH");
    std::env::set_var("RELAY_FIRMA_PRUEBA", "heredado");
    // SKILL-COMPILA-MENOS: a caller wrapper and an inherited
    // `CARGO_INCREMENTAL=0` must not reach the skill build.
    std::env::set_var("RUSTC_WRAPPER", "sccache-heredado");
    std::env::set_var("CARGO_INCREMENTAL", "0");
    std::env::set_var("CARGO_BUILD_RUSTC_WRAPPER", "sccache-generico");
    let binario = firma::compile_in(tmp.path(), &cargo, std::time::Duration::from_secs(60))
        .expect("compile heredando el entorno");
    std::env::remove_var("RELAY_FIRMA_PRUEBA");
    std::env::remove_var("RUSTC_WRAPPER");
    std::env::remove_var("CARGO_INCREMENTAL");
    std::env::remove_var("CARGO_BUILD_RUSTC_WRAPPER");
    assert!(binario.is_file(), "fake cargo leaves its binary");
    let entorno = recorded_env(&cargo);
    assert_eq!(
        entorno.get("PATH").map(String::as_str),
        Some(path_antes.as_str()),
        "el PATH del padre se hereda sin cambios"
    );
    assert_eq!(
        entorno.get("RELAY_FIRMA_PRUEBA").map(String::as_str),
        Some("heredado"),
        "se hereda todo lo del padre"
    );
    assert_eq!(
        entorno.get("RUSTC_WRAPPER").map(String::as_str),
        Some(""),
        "SKILL-COMPILA-MENOS: el wrapper heredado no llega al build (vacío = sin wrapper)"
    );
    assert_eq!(
        entorno.get("CARGO_INCREMENTAL"),
        None,
        "SKILL-COMPILA-MENOS: el incremental heredado no pisa el perfil"
    );
    assert_eq!(
        entorno.get("CARGO_BUILD_RUSTC_WRAPPER"),
        None,
        "SKILL-COMPILA-MENOS: el wrapper genérico heredado no llega al build"
    );
}

#[cfg(unix)]
#[test]
fn publishes_concurrentes_compilan_una_sola_vez() {
    let tmp = skill_dir();
    relay_core::testkit::repo::git::init(tmp.path(), "relay.rs", "fn main() {}\n").expect("repo");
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
use relay_core::testkit::repo::git::run as git_en;

#[cfg(unix)]
#[test]
fn compile_inyecta_el_head_de_la_skill() {
    let tmp = skill_dir();
    relay_core::testkit::repo::git::init(tmp.path(), "relay.rs", "fn main() {}\n").expect("repo");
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
    relay_core::testkit::repo::git::init(tmp.path(), "relay.rs", "fn main() {}\n").expect("repo");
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
    relay_core::testkit::repo::git::init(tmp.path(), "relay.rs", "fn main() {}\n").expect("repo");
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

/// INSTALAR-SIN-RESTOS: two incremental dirs of one crate, aged apart
/// with `fijar_mtime` (no sleeps). Returns (stale, newest).
#[cfg(unix)]
fn seed_incremental(skill: &Path) -> (PathBuf, PathBuf) {
    let incremental = skill.join("target").join("skill").join("incremental");
    let viejo_t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    let nuevo_t = viejo_t + std::time::Duration::from_secs(3600);
    let mk = |name: &str, cuando: std::time::SystemTime| {
        let dir = incremental.join(name);
        std::fs::create_dir_all(&dir).expect("incremental dir");
        std::fs::write(dir.join("blob"), vec![9u8; 128]).expect("blob");
        relay_core::fs::fijar_mtime(&dir, cuando).expect("fijar_mtime");
        dir
    };
    (
        mk("crateuno-hashviejo", viejo_t),
        mk("crateuno-hashnuevo", nuevo_t),
    )
}

#[cfg(unix)]
#[test]
fn publish_ok_deja_solo_el_incremental_mas_nuevo() {
    let tmp = skill_dir();
    let skill = tmp.path();
    let (viejo, nuevo) = seed_incremental(skill);
    let doble = skill.join("doble");
    std::fs::create_dir_all(&doble).expect("doble dir");
    let cargo = fake_cargo_env(&doble, 0);
    firma::publish_in(skill, None, &cargo, std::time::Duration::from_secs(60)).expect("publish ok");
    assert!(
        !viejo.exists(),
        "tras publicar, el incremental viejo se borra"
    );
    assert!(nuevo.is_dir(), "tras publicar, el incremental nuevo queda");
}

#[cfg(unix)]
#[test]
fn publish_con_compilacion_fallida_no_borra_ningun_incremental() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = skill_dir();
    let skill = tmp.path();
    let (viejo, nuevo) = seed_incremental(skill);
    let doble = skill.join("doble");
    std::fs::create_dir_all(&doble).expect("doble dir");
    let cargo = doble.join("cargo");
    std::fs::write(&cargo, "#!/bin/sh\nexit 1\n").expect("cargo que falla");
    std::fs::set_permissions(&cargo, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let err = firma::publish_in(skill, None, &cargo, std::time::Duration::from_secs(60))
        .expect_err("una compilacion fallida no publica");
    assert!(!err.to_string().is_empty(), "el fallo se reporta");
    assert!(
        viejo.is_dir(),
        "con la compilacion fallida no se borra el viejo"
    );
    assert!(
        nuevo.is_dir(),
        "con la compilacion fallida no se borra el nuevo"
    );
}
