//! Session editor of gate children: `con_entorno_dev` pins a non-interactive
//! editor on top of the explicit per-run `extra` and the project's
//! `[entorno_dev]`, so no phase under a headless gate child can hang on an
//! editor.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_gate::tree::con_entorno_dev;
use std::collections::BTreeMap;

fn project_with(toml: &str) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tmp.path().join(".agent-relay")).unwrap();
    std::fs::write(tmp.path().join(".agent-relay/proyecto.toml"), toml).unwrap();
    tmp
}

#[test]
fn gate_children_pin_the_session_editor() {
    let project = project_with("gate = \"make gate\"\n");
    let env = con_entorno_dev(project.path(), &BTreeMap::new());
    for (k, v) in relay_core::entorno::SESSION_NO_EDITOR {
        assert_eq!(env.get(k).map(String::as_str), Some(v), "gate pins {k}={v}");
    }
}

#[test]
fn the_pin_wins_over_extra_and_declared_values() {
    let project = project_with("[entorno_dev]\nGIT_EDITOR = \"vi\"\n");
    let extra = BTreeMap::from([("EDITOR".to_string(), "nano".to_string())]);
    let env = con_entorno_dev(project.path(), &extra);
    assert_eq!(env.get("GIT_EDITOR").map(String::as_str), Some("true"));
    assert_eq!(env.get("EDITOR").map(String::as_str), Some("true"));
    assert_eq!(
        env.get("GIT_SEQUENCE_EDITOR").map(String::as_str),
        Some("true")
    );
    assert_eq!(env.get("VISUAL").map(String::as_str), Some("true"));
}

#[test]
fn unrelated_entries_still_merge_as_before() {
    let project = project_with("[entorno_dev]\nOTRA = \"1\"\n");
    let extra = BTreeMap::from([("EXTRA".to_string(), "2".to_string())]);
    let env = con_entorno_dev(project.path(), &extra);
    assert_eq!(env.get("OTRA").map(String::as_str), Some("1"));
    assert_eq!(env.get("EXTRA").map(String::as_str), Some("2"));
}
