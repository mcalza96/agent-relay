//! Native signer identity (`firmante`). Replaces the Python tests of
//! `harness.sesion_actual`, `sesion_registrada` and `_tomar_concesion`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_engine::firmante::{
    adapters, dir_adapters, sesion_actual, sesion_registrada, Adapter, Firmante, Sistema,
};
use relay_harness::cli_harness::CliHarness;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;

struct Doble {
    vars: HashMap<String, String>,
    tabla: HashMap<String, (i64, String)>,
    inicios: HashMap<i64, String>,
}

impl Sistema for Doble {
    fn var(&self, n: &str) -> Option<String> {
        self.vars.get(n).cloned()
    }
    fn yo(&self) -> i64 {
        300
    }
    fn tabla(&self) -> Option<HashMap<String, (i64, String)>> {
        Some(self.tabla.clone())
    }
    fn inicio(&self, pid: i64) -> Option<String> {
        self.inicios.get(&pid).cloned()
    }
}

fn claude() -> Vec<Adapter> {
    vec![Adapter {
        nombre: "claude".into(),
        variables_sesion: vec!["CLAUDE_CODE_SESSION_ID".into()],
        ejecutables: vec!["claude".into()],
    }]
}

/// This process (300) runs under `bash` (200) under `claude` (100).
fn doble(sid: Option<&str>, bajo_claude: bool) -> Doble {
    let mut tabla = HashMap::new();
    tabla.insert("300".into(), (200, "relay aprobar".into()));
    tabla.insert("200".into(), (100, "/bin/zsh -c x".into()));
    let padre = if bajo_claude {
        "/usr/local/bin/claude --resume"
    } else {
        "/usr/bin/login"
    };
    tabla.insert("100".into(), (1, padre.into()));
    Doble {
        vars: sid
            .map(|s| HashMap::from([("CLAUDE_CODE_SESSION_ID".to_string(), s.to_string())]))
            .unwrap_or_default(),
        tabla,
        inicios: HashMap::from([(100, "Mon Dec  7 10:00:00 2026".to_string())]),
    }
}

fn registro(root: &Path, v: &Value) {
    std::fs::write(root.join(".pm-sessions.json"), v.to_string()).unwrap();
}

fn leer(root: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(root.join(".pm-sessions.json")).unwrap()).unwrap()
}

#[test]
fn an_inherited_variable_does_not_accredit_without_the_harness_ancestor() {
    let a = claude();
    assert_eq!(
        sesion_actual(&a, &doble(Some("s1"), true)),
        Some(("claude".into(), "s1".into()))
    );
    assert_eq!(sesion_actual(&a, &doble(Some("s1"), false)), None);
    assert_eq!(sesion_actual(&a, &doble(None, true)), None);
}

#[test]
fn the_registered_session_takes_the_lease_once() {
    let d = tempfile::tempdir().unwrap();
    registro(d.path(), &json!({"PO": {"harness": "claude", "id": "s1"}}));
    let a = claude();
    let s = doble(Some("s1"), true);
    let f = Firmante {
        root: d.path(),
        adapters: &a,
        propio: "opencode",
        sistema: &s,
    };
    assert_eq!(
        sesion_registrada(&f, "PO").unwrap(),
        Some(("claude".into(), "s1".into()))
    );
    assert_eq!(
        leer(d.path())["PO"]["proceso"],
        json!({"pid": 100, "inicio": "Mon Dec  7 10:00:00 2026"})
    );
    assert_eq!(
        sesion_registrada(&f, "PO").unwrap(),
        Some(("claude".into(), "s1".into()))
    );
    assert_eq!(sesion_registrada(&f, "PM-x").unwrap(), None);
}

#[test]
fn another_session_or_a_live_foreign_lease_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let a = claude();
    registro(d.path(), &json!({"PO": {"harness": "claude", "id": "s9"}}));
    let s = doble(Some("s1"), true);
    let f = Firmante {
        root: d.path(),
        adapters: &a,
        propio: "opencode",
        sistema: &s,
    };
    let e = sesion_registrada(&f, "PO").unwrap_err();
    assert!(e.contains("no es la registrada (claude s9)"), "{e}");

    let mut vivo = doble(Some("s1"), true);
    vivo.inicios.insert(555, "Sun Dec  6 09:00:00 2026".into());
    registro(
        d.path(),
        &json!({"PO": {"harness": "claude", "id": "s1",
                        "proceso": {"pid": 555, "inicio": "Sun Dec  6 09:00:00 2026"}}}),
    );
    let f = Firmante {
        root: d.path(),
        adapters: &a,
        propio: "opencode",
        sistema: &vivo,
    };
    let e = sesion_registrada(&f, "PO").unwrap_err();
    assert!(e.contains("ya la firma el proceso 555"), "{e}");
}

#[test]
fn without_a_session_id_a_registered_mailbox_fails_closed() {
    let d = tempfile::tempdir().unwrap();
    registro(d.path(), &json!({"PO": "s1"}));
    let a = claude();
    let s = doble(None, true);
    let f = Firmante {
        root: d.path(),
        adapters: &a,
        propio: "claude",
        sistema: &s,
    };
    let e = sesion_registrada(&f, "PO").unwrap_err();
    assert!(
        e.contains("sin sesión reconocible") && e.contains("la registrada es s1"),
        "{e}"
    );
}

/// The manifests and the live adapters name the same variables and
/// executables. Migrated adapters answer through their Rust side (claude and
/// codex through [`CliHarness`], whose launch argv carries the manifest
/// executable; opencode through the store harness, whose service resolves
/// the manifest executable). The ficticio test double is manifest-only:
/// its Python port is deleted (PY-RESIDUO-NUCLEO) and the in-memory double
/// has no process, so no executable by design. An adapter with neither a
/// source nor a named exception fails here instead of drifting silently.
#[test]
fn every_manifest_matches_its_python_adapter() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../adapters");
    let todos = adapters(&dir);
    assert!(todos.iter().any(|a| a.nombre == "claude"));
    for a in todos {
        if let Ok(py) = std::fs::read_to_string(dir.join(&a.nombre).join("harness.py")) {
            for v in &a.variables_sesion {
                assert!(py.contains(&format!("\"{v}\"")), "{}: {v}", a.nombre);
            }
            for e in &a.ejecutables {
                assert!(py.contains(&format!("\"{e}\"")), "{}: {e}", a.nombre);
            }
        } else if a.nombre == "ficticio" {
            assert_eq!(
                a.variables_sesion,
                vec!["FICTICIO_SESSION_ID".to_string()],
                "ficticio session variable"
            );
            assert!(
                a.ejecutables.is_empty(),
                "ficticio: the in-memory double names no executable"
            );
            continue;
        } else {
            assert!(
                !a.ejecutables.is_empty(),
                "{}: no ejecutables in adapter.toml",
                a.nombre
            );
            assert!(
                !a.variables_sesion.is_empty(),
                "{}: no variables_sesion in adapter.toml",
                a.nombre
            );
            let h: Option<CliHarness> = match a.nombre.as_str() {
                "claude" => Some(CliHarness::claude(
                    &a.ejecutables[0],
                    Path::new("/fake/hook.js").to_path_buf(),
                    Box::new(|_| None),
                )),
                "codex" => Some(CliHarness::codex(&a.ejecutables[0])),
                "grok" => Some(CliHarness::grok(
                    &a.ejecutables[0],
                    Path::new("/fake/grok-hook.js").to_path_buf(),
                )),
                // Migrated (PY-CUT-OPENCODE): no `CliHarness` carries the
                // opencode launch; the manifest is the source the store
                // harness and the service resolve. The lock keeps it naming
                // the session variable and executables the port relied on.
                "opencode" => {
                    assert_eq!(
                        a.variables_sesion,
                        vec!["OPENCODE_SESSION_ID".to_string()],
                        "opencode session variable"
                    );
                    assert_eq!(
                        a.ejecutables,
                        vec![
                            "opencode".to_string(),
                            "opencode-real".to_string(),
                            "opencode-pty".to_string()
                        ],
                        "opencode executables"
                    );
                    None
                }
                otro => {
                    panic!("{otro}: adapter.toml without harness.py and without CliHarness support")
                }
            };
            if let Some(h) = h {
                let argv = h.comando_aviso("aviso", "ses-1", None);
                assert_eq!(argv[0], a.ejecutables[0], "{}", a.nombre);
            }
        }
    }
}

#[test]
fn dir_adapters_is_the_adapters_folder_of_the_root() {
    assert_eq!(
        dir_adapters(Path::new("/repo/skill")).as_path(),
        Path::new("/repo/skill/adapters")
    );
}
