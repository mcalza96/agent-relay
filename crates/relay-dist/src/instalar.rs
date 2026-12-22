//! Native `dist install` (RUST-92B-INSTALL): parity port of `dist/install.py`.
//!
//! Installs project entries (the `AGENTS.md`/`CLAUDE.md` pointer, `.opencode`
//! plugins, per-harness hooks), not just binary plus skill. Entry contents
//! live in [`super::entradas`]; the atomic skill install already lives in
//! [`super::snapshot`] (RUST-56) and is reused, not repeated here.
//!
//! Split of effects (PLAN 6.0, same as RUST-56): the binary decides and
//! performs the file writes; the Python bridge keeps what only its runtime
//! owns (harness adapter loading for `conectar_anclas`/`instalar_enganches`,
//! the merge-driver registration owned by the receipts ticket, the gate
//! preset prompt plus `contrato.main` matrix). Intentional gaps are listed
//! in the PR, like `update` documents its own.

use std::path::Path;
use thiserror::Error;

use super::entradas::Modo;

/// What can fail while installing entries.
#[derive(Debug, Error)]
pub enum Error {
    /// A filesystem step failed.
    #[error("install {paso}: {detalle}")]
    Falla {
        /// Step being performed (`leer`, `escribir`).
        paso: &'static str,
        /// OS detail.
        detalle: String,
    },
}

/// Inputs the bridge gathers (env, config, repo layout); the binary decides.
pub struct Parametros<'a> {
    /// Project receiving the entries.
    pub project: &'a Path,
    /// Management root holding the adapters replicas (`raiz_gestion`).
    pub gestion: &'a Path,
    /// Adapters checkout the hooks are scanned from.
    pub adapters_dir: &'a Path,
    /// Running default whose folder name prefixes the modules.
    pub adapters_base: &'a Path,
    /// How the project runs (validated).
    pub modo: Modo,
    /// Only verify, write nothing.
    pub check: bool,
    /// Replace reviewed old implementations.
    pub replace: bool,
    /// Project binary (binary mode only, resolved via `ruta_binario`).
    pub pyz: Option<&'a Path>,
}

/// What the install decided: written entries plus blocking ones.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Hecho {
    /// Entries written (`check` leaves it empty).
    pub escritos: Vec<String>,
    /// Entries missing or shadowing live code.
    pub errores: Vec<String>,
    /// Non-blocking notices, one per affected file (INSTALL-SIN-ATAJOS-PY).
    pub warnings: Vec<String>,
}

/// Old mark composed so removing the root stops matching it (parity: the
/// Python composes the mark for the same `git grep` reason).
const MARCA_VIEJA: &str = "Generado por scrum-kanban-agents/scripts/install.py";

/// Stale helper only the plugin copies used (parity).
const LEGADO: &str = ".opencode/lib/gestion.js";

/// Names of the Python shortcuts `install` used to write under `scripts/`.
/// Kept only so a reinstall can recognize its own leftover files.
const LEGACY_SHORTCUT_NAMES: [&str; 4] = ["inbox", "focus", "archivar", "gestion"];

/// Byte content of the old source-mode shortcut template (`{name}` slot),
/// retained solely for the legacy cleanup comparison below.
const LEGACY_PY_ENTRY: &str = r#"#!/usr/bin/env python3
# Generado por relay install. Lógica en la skill.
import os as _os
import runpy as _runpy
import sys as _sys
_skill = _os.environ.get("SCRUM_SKILL", _os.path.expanduser("~/.agents/skills/scrum-kanban-agents"))
_sys.path.insert(0, _os.path.join(_skill, "scripts"))
from core import paths as _paths
globals().update(_runpy.run_path(str(_paths.script("{name}")), run_name=__name__))
"#;

/// Byte content of the old binary-mode shortcut template (`{name}` slot),
/// retained solely for the legacy cleanup comparison below.
const LEGACY_PY_BINARIO: &str = r#"#!/usr/bin/env python3
# Generado por relay init en modo binario. Ejecuta el binario del proyecto.
import os as _os
import sys as _sys
_pyz = _os.path.join(_os.path.dirname(_os.path.abspath(__file__)), "..", "relay.pyz")
_os.execv(_sys.executable, [_sys.executable, _pyz, "{name}", *_sys.argv[1:]])
"#;

/// Removes leftover Python shortcuts from previous installs.
///
/// A `scripts/<name>.py` byte-identical to an old generated template is
/// install-owned: a real reinstall deletes it (reported in `escritos`),
/// while `check` only reports it as stale. Any other content is the
/// user's own file: it is never touched, not even with `replace`, and
/// warns exactly once per file. External hooks in installed projects may
/// still point at these paths; only the modified case is safe to keep,
/// which is why the warning names the native replacement command.
fn cleanup_legacy_shortcuts(p: &Parametros<'_>, hecho: &mut Hecho) -> Result<(), Error> {
    for name in LEGACY_SHORTCUT_NAMES {
        let rel = format!("scripts/{name}.py");
        let path = p.project.join(&rel);
        let Some(texto) = leer_viejo(&path)? else {
            continue;
        };
        let generated = LEGACY_PY_ENTRY.replace("{name}", name);
        let generated_binary = LEGACY_PY_BINARIO.replace("{name}", name);
        if texto == generated || texto == generated_binary {
            if p.check {
                hecho.errores.push(rel);
            } else {
                std::fs::remove_file(&path).map_err(|e| Error::Falla {
                    paso: "escribir",
                    detalle: format!("no se puede escribir {} ({e})", path.display()),
                })?;
                hecho.escritos.push(rel);
            }
        } else {
            hecho.warnings.push(format!(
                "{rel} tiene contenido propio y no se tocó; usa `relay {name}`"
            ));
        }
    }
    Ok(())
}

/// Removes the generated loader under its old filename.
///
/// Install already wrote `relay.js` and the new stubs, so nobody
/// imports the old file any more — except a hand-edited stub the
/// install kept: it still imports `../lib/scrum.js`, so deleting the
/// old loader would break its plugin. A byte-generated old loader is
/// install-owned and is deleted (reported in `escritos`); `check`
/// only reports it. When a kept stub of the same family still imports
/// it, the loader stays and the warning names both files. Any other
/// content is the user's own file: it is left untouched and warns once.
fn cleanup_legacy_loader(p: &Parametros<'_>, hecho: &mut Hecho) -> Result<(), Error> {
    let vieja_skill = format!(
        "{}/{}",
        super::skill::SKILL_BASES[0],
        super::skill::SKILL_NAME_VIEJA
    );
    let generados = [
        super::entradas::JS_LOADER.to_string(),
        super::entradas::JS_LOADER.replace(super::skill::SKILL_DIR_REL, &vieja_skill),
    ];
    let entradas = super::entradas::entries(p.adapters_dir, p.adapters_base);
    for rel in entradas.keys() {
        let Some(vieja) = super::entradas::ruta_loader_vieja(rel) else {
            continue;
        };
        let path = p.project.join(&vieja);
        let Some(texto) = leer_viejo(&path)? else {
            continue;
        };
        if generados.iter().any(|g| g.trim() == texto.trim()) {
            let familia = vieja
                .strip_suffix(&format!("/lib/{}", super::entradas::LOADER_VIEJO))
                .unwrap_or_default()
                .to_string();
            let import_viejo = format!("../lib/{}", super::entradas::LOADER_VIEJO);
            let mut referenciadores: Vec<String> = Vec::new();
            for otra in entradas.keys() {
                if otra == rel || !otra.starts_with(&format!("{familia}/")) {
                    continue;
                }
                if let Some(contenido) = leer_viejo(&p.project.join(otra))? {
                    if contenido.contains(&import_viejo) {
                        referenciadores.push(otra.clone());
                    }
                }
            }
            if !referenciadores.is_empty() {
                hecho.warnings.push(format!(
                    "{vieja} se conservó porque {} todavía importa {import_viejo}; \
                     actualízalo a ../lib/relay.js para poder borrarlo",
                    referenciadores.join(", ")
                ));
            } else if p.check {
                hecho.errores.push(vieja);
            } else {
                std::fs::remove_file(&path).map_err(|e| Error::Falla {
                    paso: "escribir",
                    detalle: format!("no se puede escribir {} ({e})", path.display()),
                })?;
                hecho.escritos.push(vieja);
            }
        } else {
            hecho
                .warnings
                .push(format!("{vieja} tiene contenido propio y no se tocó"));
        }
    }
    Ok(())
}

/// Reads one entry, `None` when absent; any other IO error fails closed.
fn leer_viejo(path: &Path) -> Result<Option<String>, Error> {
    match std::fs::read_to_string(path) {
        Ok(texto) => Ok(Some(texto)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Error::Falla {
            paso: "leer",
            detalle: format!("no se puede leer {} ({e})", path.display()),
        }),
    }
}

/// Installs (or verifies with `check`) every entry (parity with
/// `dist.install.install`).
///
/// Hooks, the merge driver and the gate preset stay with the bridge (see the
/// module docs); everything decided here (freshness, pointer appends,
/// shadows, the binary-mode requirement, the legacy removal and the
/// management replicas) is reported in [`Hecho`].
pub fn instalar(p: &Parametros<'_>) -> Result<Hecho, Error> {
    let mut hecho = Hecho::default();
    let nombre_adapters = p
        .adapters_base
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    for (relative, content) in super::entradas::entries(p.adapters_dir, p.adapters_base) {
        let path = p.project.join(&relative);
        let viejo = leer_viejo(&path)?;
        let es_proyecto = super::entradas::ENTRADAS_DE_PROYECTO.contains(&relative.as_str());
        if super::entradas::entrada_vigente(
            viejo.as_deref(),
            &content,
            es_proyecto,
            super::entradas::PUNTERO,
        ) {
            continue;
        }
        if es_proyecto && viejo.is_some() && !p.check {
            let viejo = viejo.unwrap_or_default();
            let separador = if viejo.is_empty() || viejo.ends_with("\n\n") {
                ""
            } else if viejo.ends_with('\n') {
                "\n"
            } else {
                "\n\n"
            };
            let nuevo = format!("{viejo}{separador}{}", super::entradas::PUNTERO);
            super::entradas::asegurar_padre(&path)?;
            std::fs::write(&path, nuevo).map_err(|e| Error::Falla {
                paso: "escribir",
                detalle: format!("no se puede escribir {} ({e})", path.display()),
            })?;
            hecho.escritos.push(relative);
            continue;
        }
        let vigente = viejo.as_deref().is_some_and(|v| {
            v.contains("Generado por relay install")
                || v.contains(MARCA_VIEJA)
                || v.contains("Generado por relay init")
        });
        if p.check || (viejo.is_some() && !vigente && !p.replace) {
            hecho.errores.push(relative);
            continue;
        }
        super::entradas::asegurar_padre(&path)?;
        std::fs::write(&path, content).map_err(|e| Error::Falla {
            paso: "escribir",
            detalle: format!("no se puede escribir {} ({e})", path.display()),
        })?;
        hecho.escritos.push(relative);
    }
    cleanup_legacy_shortcuts(p, &mut hecho)?;
    cleanup_legacy_loader(p, &mut hecho)?;
    if p.modo == Modo::Binario {
        let falta = match p.pyz {
            Some(pyz) if pyz.is_file() => None,
            Some(pyz) => Some(pyz.to_string_lossy().into_owned()),
            None => Some("relay.pyz".to_string()),
        };
        if let Some(falta) = falta {
            hecho
                .errores
                .push(format!("{falta} (falta: instala con el pyz)"));
        }
    }
    let legado = p.project.join(LEGADO);
    if legado.exists() {
        if !p.check && p.replace {
            let _ = std::fs::remove_file(&legado);
        } else {
            hecho.errores.push(LEGADO.to_string());
        }
    }
    let copias = p.gestion.join(&nombre_adapters);
    if copias.is_dir() {
        let mut resto: Vec<String> = Vec::new();
        let mut pendientes = vec![copias];
        while let Some(dir) = pendientes.pop() {
            let Ok(lectura) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entrada in lectura.flatten() {
                let ruta = entrada.path();
                if ruta.is_dir() {
                    pendientes.push(ruta);
                } else if ruta.is_file() {
                    resto.push(
                        ruta.strip_prefix(p.gestion)
                            .unwrap_or(&ruta)
                            .to_string_lossy()
                            .into_owned(),
                    );
                }
            }
        }
        resto.sort();
        hecho.errores.extend(resto);
    }
    Ok(hecho)
}

/// The `relay dist install` report lines (parity with `install.main`).
#[must_use]
pub fn informe(hecho: &Hecho, check: bool) -> String {
    let mut salida = if hecho.errores.is_empty() {
        format!(
            "OK: entradas canónicas {}\n",
            if check { "verificadas" } else { "instaladas" }
        )
    } else {
        format!(
            "Entradas ausentes o replicadas: {}\n",
            hecho.errores.join(", ")
        )
    };
    for aviso in &hecho.warnings {
        salida.push_str(&format!("Aviso: {aviso}\n"));
    }
    salida
}
