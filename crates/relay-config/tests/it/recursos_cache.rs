//! RESOURCES-CACHE reader: `[resources.cache]` parses strict (`deny_unknown_fields`)
//! in `leer_estricto` (`leer` is the tolerant default, CONFIG-DESFASE-BINARIO)
//! and resolves fail-open (missing `requires` or unusable `dir` → no env, one warning).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_config::proyecto::cache_env;
use std::collections::BTreeMap;

/// A program every platform has on PATH, for `requires` to find.
fn programa_del_sistema() -> &'static str {
    if cfg!(windows) {
        "cmd"
    } else {
        "sh"
    }
}

fn proyecto_con(texto: &str) -> (tempfile::TempDir, relay_config::ProyectoConfig) {
    let tmp = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(tmp.path().join(".agent-relay")).expect(".agent-relay dir");
    std::fs::write(tmp.path().join(".agent-relay/proyecto.toml"), texto).expect("fixture");
    let config = relay_config::leer(tmp.path()).expect("the fixture reads");
    (tmp, config)
}

#[test]
fn full_cache_reads_with_defaults() {
    let (_tmp, config) = proyecto_con(
        "[resources.cache]\n\
         dir = \"/tmp/x-cache\"\n\
         env = { RUSTC_WRAPPER = \"sccache\", SCCACHE_DIR = \"{dir}\" }\n\
         requires = \"sccache\"\n\
         server = \"cache-server --start\"\n\
         server_stop = \"cache-server --stop\"\n",
    );
    let cache = config
        .resources
        .expect("has [resources]")
        .cache
        .expect("has cache");
    assert_eq!(cache.dir, "/tmp/x-cache");
    assert_eq!(cache.env["RUSTC_WRAPPER"], "sccache");
    assert_eq!(cache.requires.as_deref(), Some("sccache"));
    assert_eq!(cache.server.as_deref(), Some("cache-server --start"));
    assert_eq!(cache.server_stop.as_deref(), Some("cache-server --stop"));
}

#[test]
fn minimal_cache_without_env_or_requires() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("x-cache");
    let texto = format!("[resources.cache]\ndir = '{}'\n", dir.display());
    std::fs::create_dir_all(tmp.path().join(".agent-relay")).expect("dir");
    std::fs::write(tmp.path().join(".agent-relay/proyecto.toml"), texto).expect("fixture");
    let config = relay_config::leer(tmp.path()).expect("the fixture reads");
    let cache = config
        .resources
        .as_ref()
        .expect("has [resources]")
        .cache
        .as_ref()
        .expect("has cache");
    assert!(cache.env.is_empty());
    assert_eq!(cache.requires, None);
    let (env, warnings) = cache_env(&config);
    assert_eq!(env, BTreeMap::new());
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(dir.is_dir(), "the core creates dir");
}

#[test]
fn unknown_key_in_resources_fails() {
    let tmp = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(tmp.path().join(".agent-relay")).expect("dir");
    std::fs::write(
        tmp.path().join(".agent-relay/proyecto.toml"),
        "[resources]\ntienda = 1\n",
    )
    .expect("fixture");
    let error = relay_config::leer_estricto(tmp.path()).expect_err("unknown fields fail");
    assert!(error.to_string().contains("tienda"), "{error}");
}

#[test]
fn unknown_key_in_cache_fails() {
    let tmp = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(tmp.path().join(".agent-relay")).expect("dir");
    std::fs::write(
        tmp.path().join(".agent-relay/proyecto.toml"),
        "[resources.cache]\ndir = \"/tmp/x\"\ncommutador = 1\n",
    )
    .expect("fixture");
    let error = relay_config::leer_estricto(tmp.path()).expect_err("unknown fields fail");
    assert!(error.to_string().contains("commutador"), "{error}");
}

#[test]
fn cache_without_dir_fails_to_read() {
    let tmp = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(tmp.path().join(".agent-relay")).expect("dir");
    std::fs::write(
        tmp.path().join(".agent-relay/proyecto.toml"),
        "[resources.cache]\nenv = { A = \"b\" }\n",
    )
    .expect("fixture");
    relay_config::leer(tmp.path()).expect_err("dir is required");
}

#[test]
fn without_resources_no_env_no_warnings() {
    let (_tmp, config) = proyecto_con("gate = \"make gate\"\n");
    assert_eq!(config.resources, None);
    assert_eq!(cache_env(&config), (BTreeMap::new(), Vec::new()));
}

#[test]
fn present_requires_injects_env_with_expanded_dir_and_creates_it() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("build-cache");
    let texto = format!(
        "[resources.cache]\ndir = \"{}\"\nrequires = \"{}\"\n\
         env = {{ RUSTC_WRAPPER = \"sccache\", SCCACHE_DIR = \"{{dir}}/sub\" }}\n",
        // Slash spelling: a raw `C:\…` is an invalid TOML escape.
        relay_core::fs::ruta_externa(&dir),
        programa_del_sistema()
    );
    std::fs::create_dir_all(tmp.path().join(".agent-relay")).expect("dir");
    std::fs::write(tmp.path().join(".agent-relay/proyecto.toml"), texto).expect("fixture");
    let config = relay_config::leer(tmp.path()).expect("the fixture reads");
    let (env, warnings) = cache_env(&config);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(
        env.get("RUSTC_WRAPPER").map(String::as_str),
        Some("sccache")
    );
    let esperado = format!("{}/sub", relay_core::fs::ruta_externa(&dir));
    assert_eq!(
        env.get("SCCACHE_DIR").map(String::as_str),
        Some(esperado.as_str())
    );
    assert!(dir.is_dir(), "the core creates dir");
}

#[test]
fn missing_requires_injects_no_env_and_warns_once() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("build-cache");
    let texto = format!(
        "[resources.cache]\ndir = \"{}\"\nrequires = \"relay-cache-falta-xyz\"\n\
         env = {{ RUSTC_WRAPPER = \"sccache\" }}\n",
        // Slash spelling: a raw `C:\…` is an invalid TOML escape.
        relay_core::fs::ruta_externa(&dir)
    );
    std::fs::create_dir_all(tmp.path().join(".agent-relay")).expect("dir");
    std::fs::write(tmp.path().join(".agent-relay/proyecto.toml"), texto).expect("fixture");
    let config = relay_config::leer(tmp.path()).expect("the fixture reads");
    let (env, warnings) = cache_env(&config);
    assert_eq!(env, BTreeMap::new());
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].contains("relay-cache-falta-xyz"),
        "{}",
        warnings[0]
    );
    assert!(!dir.exists(), "fail-open: sin env no se crea nada");
}

#[test]
fn home_in_dir_expands_to_home() {
    let casa = tempfile::tempdir().expect("tempdir");
    let _isolated_home = relay_core::testkit::IsolatedHome::with_home(Some(casa.path()));
    let texto = format!(
        "[resources.cache]\ndir = \"~/.cache/agent-relay/prueba\"\nrequires = \"{}\"\n",
        programa_del_sistema()
    );
    let (_tmp, config) = proyecto_con(&texto);
    let (env, warnings) = cache_env(&config);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(env.is_empty());
    assert!(
        casa.path().join(".cache/agent-relay/prueba").is_dir(),
        "the core creates dir under HOME"
    );
}

/// A fake cache server: a script that appends its first argument
/// (`start`/`stop`) to a log, so each test sees the calls in order.
#[cfg(unix)]
fn preparar_servidor_falso() -> (tempfile::TempDir, std::path::PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let base = tempfile::tempdir().expect("tempdir");
    let log = base.path().join("calls.log");
    let script = base.path().join("fake-server");
    std::fs::write(
        &script,
        format!("#!/bin/sh\nprintf '%s\\n' \"$1\" >> '{}'\n", log.display()),
    )
    .expect("fake server script");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
        .expect("fake server executable");
    (base, log)
}

#[cfg(unix)]
fn config_con_servidor_falso(
    base: &std::path::Path,
    valor_env: &str,
    con_stop: bool,
) -> (tempfile::TempDir, relay_config::ProyectoConfig) {
    let dir_cache = base.join("cache");
    let script = base.join("fake-server");
    let stop = if con_stop {
        format!("server_stop = \"'{}' stop\"\n", script.display())
    } else {
        String::new()
    };
    let texto = format!(
        "[resources.cache]\ndir = '{}'\nenv = {{ CACHE_PRUEBA = \"{valor_env}\" }}\n\
         server = \"'{}' start\"\n{stop}",
        dir_cache.display(),
        script.display()
    );
    proyecto_con(&texto)
}

#[cfg(unix)]
fn calls(log: &std::path::Path) -> Vec<String> {
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

#[cfg(unix)]
fn limpiar_calls(log: &std::path::Path) {
    let _ = std::fs::remove_file(log);
}

#[cfg(unix)]
#[test]
fn server_with_same_env_recorded_only_starts() {
    let (base, log) = preparar_servidor_falso();
    let (_proyecto, config) = config_con_servidor_falso(base.path(), "uno", true);
    let _ = cache_env(&config);
    limpiar_calls(&log);
    let _ = cache_env(&config);
    assert_eq!(calls(&log), ["start"]);
    assert!(
        base.path().join("cache/server.env").is_file(),
        "the env the server started with is recorded"
    );
}

#[cfg(unix)]
#[test]
fn server_with_missing_or_changed_env_record_stops_then_starts() {
    let (base, log) = preparar_servidor_falso();
    let (_proyecto, config) = config_con_servidor_falso(base.path(), "uno", true);
    let _ = cache_env(&config);

    // The record is gone: the server may be running with who-knows-what env.
    limpiar_calls(&log);
    std::fs::remove_file(base.path().join("cache/server.env")).expect("drop the record");
    let _ = cache_env(&config);
    assert_eq!(calls(&log), ["stop", "start"]);

    // The declared env changed: restart with it and record the new env.
    limpiar_calls(&log);
    let (_proyecto2, config2) = config_con_servidor_falso(base.path(), "dos", true);
    let _ = cache_env(&config2);
    assert_eq!(calls(&log), ["stop", "start"]);
    limpiar_calls(&log);
    let _ = cache_env(&config2);
    assert_eq!(calls(&log), ["start"]);
}

#[cfg(unix)]
#[test]
fn server_without_stop_only_starts_and_records_nothing() {
    let (base, log) = preparar_servidor_falso();
    let (_proyecto, config) = config_con_servidor_falso(base.path(), "uno", false);
    let _ = cache_env(&config);
    assert_eq!(calls(&log), ["start"]);
    limpiar_calls(&log);
    let (_proyecto2, config2) = config_con_servidor_falso(base.path(), "dos", false);
    let _ = cache_env(&config2);
    assert_eq!(calls(&log), ["start"]);
    assert!(
        !base.path().join("cache/server.env").exists(),
        "without server_stop there is no env record, as before"
    );
}
