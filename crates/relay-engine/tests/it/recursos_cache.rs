//! RESOURCES-CACHE dev side: the env the `relay config env-cache` binary (which
//! `scripts/harness.py` merges into the dev spawn) resolves for a project —
//! the exact declared env with `{dir}` expanded and `dir` created, nothing
//! without the section, and fail-open (no env, one warning) without `requires`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_config::proyecto::cache_env;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn proyecto(texto: &str) -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tmp.path().join(".agent-relay")).unwrap();
    std::fs::write(tmp.path().join(".agent-relay/proyecto.toml"), texto).unwrap();
    let dir = tmp.path().to_path_buf();
    (tmp, dir)
}

fn leer(dir: &Path) -> relay_config::ProyectoConfig {
    relay_config::leer(dir).expect("the fixture reads")
}

/// A program every platform has on PATH, for `requires` to find.
fn programa_del_sistema() -> &'static str {
    if cfg!(windows) {
        "cmd"
    } else {
        "sh"
    }
}

#[test]
fn dev_launch_gets_the_declared_env_with_dir_expanded() {
    let cache = tempfile::tempdir().unwrap();
    let dir = cache.path().join("build-cache");
    let texto = format!(
        "[resources.cache]\ndir = {}\nrequires = \"{}\"\n\
         env = {{ RUSTC_WRAPPER = \"sccache\", SCCACHE_DIR = \"{{dir}}\" }}\n",
        relay_core::testkit::repo::quoted_path(&dir),
        programa_del_sistema()
    );
    let (_tmp, project) = proyecto(&texto);
    let (env, warnings) = cache_env(&leer(&project));
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(
        env.get("RUSTC_WRAPPER").map(String::as_str),
        Some("sccache")
    );
    assert_eq!(
        env.get("SCCACHE_DIR").map(String::as_str),
        Some(relay_core::fs::ruta_externa(&dir)).as_deref()
    );
    assert!(dir.is_dir(), "the spawn side creates dir");
}

#[test]
fn dev_launch_without_the_section_gets_no_env() {
    let (_tmp, project) = proyecto("gate = \"make gate\"\n");
    assert_eq!(cache_env(&leer(&project)), (BTreeMap::new(), Vec::new()));
}

#[test]
fn dev_launch_with_missing_requires_gets_no_env_and_one_warning() {
    let cache = tempfile::tempdir().unwrap();
    let dir = cache.path().join("build-cache");
    let texto = format!(
        "[resources.cache]\ndir = {}\nrequires = \"relay-cache-falta-xyz\"\n\
         env = {{ RUSTC_WRAPPER = \"sccache\" }}\n",
        relay_core::testkit::repo::quoted_path(&dir)
    );
    let (_tmp, project) = proyecto(&texto);
    let (env, warnings) = cache_env(&leer(&project));
    assert_eq!(env, BTreeMap::new());
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(!dir.exists(), "fail-open: without env nothing is created");
}
