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
         requires = \"sccache\"\n",
    );
    let cache = config
        .resources
        .expect("has [resources]")
        .cache
        .expect("has cache");
    assert_eq!(cache.dir, "/tmp/x-cache");
    assert_eq!(cache.env["RUSTC_WRAPPER"], "sccache");
    assert_eq!(cache.requires.as_deref(), Some("sccache"));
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
        dir.display(),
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
    let esperado = format!("{}/sub", dir.display());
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
        dir.display()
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
    std::env::set_var("HOME", casa.path());
    #[cfg(windows)]
    std::env::set_var("USERPROFILE", casa.path());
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
