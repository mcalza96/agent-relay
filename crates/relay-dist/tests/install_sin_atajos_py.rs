//! `relay install` writes no Python shortcuts under `scripts/` anymore
//! (INSTALL-SIN-ATAJOS-PY): the native `relay` binary offers `inbox`,
//! `focus`, `archivar` and `gestion` directly. A reinstall removes a
//! leftover shortcut only when it is byte-identical to an old generated
//! template; a user-modified one is never touched and warns once.

#![allow(clippy::expect_used)]

use relay_dist::entradas::{self, Modo};
use relay_dist::instalar;
use std::path::Path;

const OLD_PY_ENTRY_INBOX: &str = r#"#!/usr/bin/env python3
# Generado por relay install. Lógica en la skill.
import os as _os
import runpy as _runpy
import sys as _sys
_skill = _os.environ.get("SCRUM_SKILL", _os.path.expanduser("~/.agents/skills/scrum-kanban-agents"))
_sys.path.insert(0, _os.path.join(_skill, "scripts"))
from core import paths as _paths
globals().update(_runpy.run_path(str(_paths.script("inbox")), run_name=__name__))
"#;

const OLD_PY_BINARIO_FOCUS: &str = r#"#!/usr/bin/env python3
# Generado por relay init en modo binario. Ejecuta el binario del proyecto.
import os as _os
import sys as _sys
_pyz = _os.path.join(_os.path.dirname(_os.path.abspath(__file__)), "..", "relay.pyz")
_os.execv(_sys.executable, [_sys.executable, _pyz, "focus", *_sys.argv[1:]])
"#;

fn parameters<'a>(
    project: &'a Path,
    gestion: &'a Path,
    adapters: &'a Path,
) -> instalar::Parametros<'a> {
    instalar::Parametros {
        project,
        gestion,
        adapters_dir: adapters,
        adapters_base: adapters,
        modo: Modo::Codigo,
        check: false,
        replace: false,
        pyz: None,
    }
}

#[test]
fn fresh_install_writes_no_python_shortcuts() {
    let project = tempfile::tempdir().expect("tempdir");
    let adapters = tempfile::tempdir().expect("tempdir");
    let p = parameters(project.path(), project.path(), adapters.path());
    let hecho = instalar::instalar(&p).expect("install");
    assert!(hecho.errores.is_empty(), "{:?}", hecho.errores);
    assert!(project.path().join("AGENTS.md").is_file(), "install ran");
    let scripts = project.path().join("scripts");
    let leftovers: Vec<String> = match std::fs::read_dir(&scripts) {
        Ok(entries) => entries
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".py"))
            .collect(),
        Err(_) => Vec::new(),
    };
    assert!(
        leftovers.is_empty(),
        "no scripts/*.py shortcut: {leftovers:?}"
    );
    let map = entradas::entries(adapters.path(), adapters.path());
    assert!(
        !map.keys().any(|k| k.starts_with("scripts/")),
        "entries map carries no shortcut: {map:?}"
    );
}

#[test]
fn reinstall_removes_byte_identical_legacy_shortcuts() {
    let project = tempfile::tempdir().expect("tempdir");
    let adapters = tempfile::tempdir().expect("tempdir");
    let scripts = project.path().join("scripts");
    std::fs::create_dir_all(&scripts).expect("mkdir");
    std::fs::write(scripts.join("inbox.py"), OLD_PY_ENTRY_INBOX).expect("old entry shortcut");
    std::fs::write(scripts.join("focus.py"), OLD_PY_BINARIO_FOCUS).expect("old binary shortcut");
    let mut p = parameters(project.path(), project.path(), adapters.path());
    p.check = true;
    let checked = instalar::instalar(&p).expect("check");
    assert!(scripts.join("inbox.py").exists(), "check writes nothing");
    assert!(
        checked.errores.iter().any(|e| e == "scripts/inbox.py"),
        "check reports the stale shortcut: {:?}",
        checked.errores
    );
    p.check = false;
    let hecho = instalar::instalar(&p).expect("reinstall");
    assert!(!scripts.join("inbox.py").exists(), "entry shortcut removed");
    assert!(
        !scripts.join("focus.py").exists(),
        "binary shortcut removed"
    );
    assert!(
        hecho.escritos.iter().any(|e| e == "scripts/inbox.py"),
        "removal reported: {:?}",
        hecho.escritos
    );
    let second = instalar::instalar(&p).expect("second reinstall");
    assert!(
        !second.escritos.iter().any(|e| e.starts_with("scripts/")),
        "idempotent: {:?}",
        second.escritos
    );
}

#[test]
fn reinstall_leaves_user_modified_shortcut_and_warns_once() {
    let project = tempfile::tempdir().expect("tempdir");
    let adapters = tempfile::tempdir().expect("tempdir");
    let scripts = project.path().join("scripts");
    std::fs::create_dir_all(&scripts).expect("mkdir");
    std::fs::write(scripts.join("inbox.py"), "# mine\n").expect("user shortcut");
    let mut p = parameters(project.path(), project.path(), adapters.path());
    p.replace = true;
    let hecho = instalar::instalar(&p).expect("reinstall");
    let kept = std::fs::read_to_string(scripts.join("inbox.py")).expect("read kept");
    assert_eq!(kept, "# mine\n", "user content is never touched");
    assert_eq!(
        hecho.warnings.len(),
        1,
        "warns exactly once: {:?}",
        hecho.warnings
    );
    assert!(
        hecho.warnings[0].contains("scripts/inbox.py"),
        "warning names the file: {:?}",
        hecho.warnings
    );
    assert!(
        !hecho.errores.iter().any(|e| e == "scripts/inbox.py"),
        "a kept user file is a warning, not an install error: {:?}",
        hecho.errores
    );
}
