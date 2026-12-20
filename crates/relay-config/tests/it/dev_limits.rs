//! `[dev_limits]`: without the section the machine computation rules, with
//! it the declared value rules, and declared `[entorno_dev]` keys win per
//! variable (DEV-RECURSOS-ACOTADOS).
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::BTreeMap;

fn project_with(text: &str) -> (tempfile::TempDir, relay_config::ProyectoConfig) {
    let tmp = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(tmp.path().join(".agent-relay")).expect("config dir");
    std::fs::write(tmp.path().join(".agent-relay/proyecto.toml"), text).expect("fixture");
    let config = relay_config::leer(tmp.path()).expect("the fixture reads");
    (tmp, config)
}

#[test]
fn without_the_section_the_machine_computation_rules() {
    let (_tmp, config) = project_with("gate = \"make gate\"\n");
    assert!(config.dev_limits.is_none());
    assert_eq!(relay_config::proyecto::dev_thread_count(&config, 10, 3), 3);
    assert_eq!(relay_config::proyecto::dev_thread_count(&config, 2, 3), 2);
}

#[test]
fn a_declared_thread_count_rules_over_the_machine() {
    let (_tmp, config) = project_with("[dev_limits]\nthreads = 7\n");
    assert_eq!(relay_config::proyecto::dev_thread_count(&config, 10, 3), 7);
    assert_eq!(relay_config::proyecto::dev_thread_count(&config, 64, 1), 7);
}

#[test]
fn zero_threads_falls_back_to_the_computation() {
    let (_tmp, config) = project_with("[dev_limits]\nthreads = 0\n");
    assert_eq!(relay_config::proyecto::dev_thread_count(&config, 10, 3), 3);
}

#[test]
fn the_cap_sets_all_five_variables() {
    let (_tmp, config) = project_with("[dev_limits]\nthreads = 4\n");
    let env = relay_config::proyecto::dev_launch_env(&config, 10, 3);
    assert_eq!(
        env,
        BTreeMap::from([
            ("RAYON_NUM_THREADS".to_string(), "4".to_string()),
            ("CARGO_BUILD_JOBS".to_string(), "4".to_string()),
            ("OMP_NUM_THREADS".to_string(), "4".to_string()),
            ("MAKEFLAGS".to_string(), "-j4".to_string()),
            ("UV_THREADPOOL_SIZE".to_string(), "4".to_string()),
        ])
    );
}

#[test]
fn declared_project_keys_win_per_variable() {
    let (_tmp, config) =
        project_with("[dev_limits]\nthreads = 9\n[entorno_dev]\nCARGO_BUILD_JOBS = \"5\"\n");
    let env = relay_config::proyecto::dev_launch_env(&config, 10, 3);
    assert_eq!(
        env.get("CARGO_BUILD_JOBS").map(String::as_str),
        Some("5"),
        "a declared key wins over the cap"
    );
    assert_eq!(env.get("RAYON_NUM_THREADS").map(String::as_str), Some("9"));
    assert_eq!(env.get("MAKEFLAGS").map(String::as_str), Some("-j9"));
}

#[test]
fn an_unreadable_project_still_gets_the_computed_caps() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let env = relay_config::proyecto::dev_launch_env_en(tmp.path(), 10, 3);
    assert_eq!(
        env,
        BTreeMap::from([
            ("RAYON_NUM_THREADS".to_string(), "3".to_string()),
            ("CARGO_BUILD_JOBS".to_string(), "3".to_string()),
            ("OMP_NUM_THREADS".to_string(), "3".to_string()),
            ("MAKEFLAGS".to_string(), "-j3".to_string()),
            ("UV_THREADPOOL_SIZE".to_string(), "3".to_string()),
        ])
    );
}
