//! Installed entries stay canonical (RUST-56): one batch check per delivery.
//!
//! The delivery gate compares every installed entry against its canonical
//! content; doing it entry by entry would spawn one bridge process per file.
//! [`atender`] answers a single `skill.vigentes` call for the whole batch.

use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The port mark of one adapter: `adapters/<name>/adapter.toml`.
///
/// Every reader of the adapter mark (the launcher, the enqueue rules, the
/// D-41 gate and both entry sets) goes through [`adapter_mark`]: the
/// `harness.py` file is never read as a mark.
pub const ADAPTER_MARK: &str = "adapter.toml";

/// The mark file of the adapter living in `dir` (`dir/adapter.toml`).
#[must_use]
pub fn adapter_mark(dir: &Path) -> PathBuf {
    dir.join(ADAPTER_MARK)
}

/// Pointer the consumer owns in its project entries (parity with
/// `core.installation.PUNTERO`).
pub const PUNTERO: &str =
    "Ver .agent-relay/README.md (agent-relay: skill, registro, ORG y FLUJO).\n";

/// Project entries that only carry the pointer (parity with
/// `core.installation._ENTRADAS_DEL_PROYECTO`).
pub const ENTRADAS_DE_PROYECTO: &[&str] = &["AGENTS.md", "CLAUDE.md"];

/// Entry names `install` writes under `scripts/` (parity with
/// `core.layout.ENTRADAS`).
pub const ENTRADAS: &[&str] = &["inbox", "focus", "archivar", "gestion"];

/// JS loader every harness plugin shares (parity with `dist.install`).
pub const JS_LOADER: &str = r#"// Generado por relay install. Lógica en la skill.
import { homedir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
const skill = process.env.SCRUM_SKILL || join(homedir(), ".agents/skills/scrum-kanban-agents");
export const load = (file) => import(pathToFileURL(join(skill, file)).href);
"#;

/// Stub of one project entry running from source (parity with
/// `dist.install.PY_ENTRY`; `{name}` is the entry name).
pub const PY_ENTRY: &str = r#"#!/usr/bin/env python3
# Generado por relay install. Lógica en la skill.
import os as _os
import runpy as _runpy
import sys as _sys
_skill = _os.environ.get("SCRUM_SKILL", _os.path.expanduser("~/.agents/skills/scrum-kanban-agents"))
_sys.path.insert(0, _os.path.join(_skill, "scripts"))
from core import paths as _paths
globals().update(_runpy.run_path(str(_paths.script("{name}")), run_name=__name__))
"#;

/// Stub of one project entry running the project binary (parity with
/// `dist.install.PY_BINARIO`, DIST-MODO).
pub const PY_BINARIO: &str = r#"#!/usr/bin/env python3
# Generado por relay init en modo binario. Ejecuta el binario del proyecto.
import os as _os
import sys as _sys
_pyz = _os.path.join(_os.path.dirname(_os.path.abspath(__file__)), "..", "relay.pyz")
_os.execv(_sys.executable, [_sys.executable, _pyz, "{name}", *_sys.argv[1:]])
"#;

/// Single-line entries: the pointer plus the OpenCode plugin (parity with
/// `core.installation._ENTRADAS_UNA_LINEA`).
pub fn una_linea() -> BTreeMap<String, String> {
    BTreeMap::from([
        ("AGENTS.md".to_string(), PUNTERO.to_string()),
        ("CLAUDE.md".to_string(), PUNTERO.to_string()),
        (
            ".opencode/plugin/agent-relay.js".to_string(),
            format!("export default {{}}; // {PUNTERO}"),
        ),
    ])
}

/// Stub loading the real source of one harness module (parity).
#[must_use]
pub fn stub(modulo: &str) -> String {
    format!(
        "// Generado por relay install. Lógica en la skill.\n\
         import {{ fileURLToPath }} from \"node:url\";\n\
         import {{ load }} from \"../lib/scrum.js\";\n\
         const {{ crear }} = await load(\"{modulo}\");\n\
         export default crear(fileURLToPath(new URL(\"../../\", import.meta.url)));\n"
    )
}

/// Harness hooks of every adapter carrying `.js` (parity with
/// `dist.install.entradas_enganches`).
///
/// `adapters_dir` is the adapters checkout being scanned; `base` is the
/// running default whose folder name prefixes the modules, like the Python
/// port reads it even when the scan comes back empty. `hook.js` and
/// `*.test.js` never ship.
#[must_use]
pub fn entradas_enganches(adapters_dir: &Path, base: &Path) -> BTreeMap<String, String> {
    let mut salida = BTreeMap::new();
    let nombre_adapters = base
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if let Ok(lectura) = std::fs::read_dir(adapters_dir) {
        let mut carpetas: Vec<std::path::PathBuf> = Vec::new();
        for entrada in lectura.flatten() {
            let ruta = entrada.path();
            if !adapter_mark(&ruta).is_file() {
                continue;
            }
            carpetas.push(ruta);
        }
        carpetas.sort();
        for carpeta in carpetas {
            let familia = match carpeta.file_name() {
                Some(n) => format!(".{}", n.to_string_lossy()),
                None => continue,
            };
            let Ok(archivos) = std::fs::read_dir(&carpeta) else {
                continue;
            };
            let mut nombres: Vec<String> = archivos
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.ends_with(".js") && n != "hook.js" && !n.ends_with(".test.js"))
                .collect();
            if nombres.is_empty() {
                continue;
            }
            nombres.sort();
            salida.insert(format!("{familia}/lib/scrum.js"), JS_LOADER.to_string());
            for nombre in nombres {
                let tallo = nombre.strip_suffix(".js").unwrap_or(&nombre);
                let modulo = format!("{nombre_adapters}/{}/{nombre}", &familia[1..]);
                salida.insert(format!("{familia}/plugin/{tallo}.js"), stub(&modulo));
            }
        }
    }
    if salida.is_empty() {
        let familia = ".opencode";
        salida.insert(format!("{familia}/lib/scrum.js"), JS_LOADER.to_string());
        for nombre in ["guard", "inbox"] {
            let modulo = format!("{nombre_adapters}/{}/{nombre}.js", &familia[1..]);
            salida.insert(format!("{familia}/plugin/{nombre}.js"), stub(&modulo));
        }
    }
    salida
}

/// Whether an entry matches its canonical content.
///
/// Project entries (`AGENTS.md`, `CLAUDE.md`) only carry the pointer line;
/// every other entry compares whole-trimmed.
#[must_use]
pub fn entrada_vigente(
    texto: Option<&str>,
    contenido: &str,
    es_proyecto: bool,
    puntero: &str,
) -> bool {
    let Some(texto) = texto else { return false };
    if es_proyecto {
        return texto.lines().any(|l| l.trim() == puntero.trim());
    }
    texto.trim() == contenido.trim()
}

/// Serves the `skill.vigentes` bridge call; `Err` is a usage error.
pub fn atender(payload: &Value) -> Result<Value, String> {
    let op = payload
        .get("op")
        .and_then(Value::as_str)
        .ok_or_else(|| "skill: la carga trae {\"op\": …}".to_string())?;
    match op {
        "skill.vigentes" => {
            let puntero = super::skill::texto_de(payload, "puntero");
            let items: Vec<bool> = payload
                .get("items")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|it| {
                            entrada_vigente(
                                it.get("texto").and_then(Value::as_str),
                                &super::skill::texto_de(it, "contenido"),
                                it.get("es_proyecto")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false),
                                &puntero,
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            Ok(json!({"vigentes": items}))
        }
        _ => Err(format!("skill: op desconocida ({op})")),
    }
}

/// How the project runs (parity with `core.config.modo_relay`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Modo {
    /// Stubs load the skill sources.
    Codigo,
    /// Stubs exec the project `relay.pyz` (DIST-MODO).
    Binario,
}

/// Parses the raw `relay` config value (parity with `modo_relay`).
///
/// `None` (no key) is `Codigo`; `binario` or a `.pyz` path is `Binario`;
/// anything else is an explicit error, never a silent fall to code.
pub fn modo_de(crudo: Option<&str>) -> Result<Modo, String> {
    match crudo {
        None => Ok(Modo::Codigo),
        Some(valor) => {
            if valor.to_lowercase() == "binario" || valor.ends_with(".pyz") {
                Ok(Modo::Binario)
            } else if valor.to_lowercase() == "codigo" {
                Ok(Modo::Codigo)
            } else {
                Err(format!(
                    "relay = {valor:?} desconocido: usa \"binario\", \"codigo\" o una ruta a un .pyz"
                ))
            }
        }
    }
}

/// Project `relay.pyz`, or `None` outside binary mode (parity with
/// `core.config.ruta_binario`).
///
/// An explicit `.pyz` path resolves against the project when relative;
/// otherwise the binary lives at the project root (`DIST-MODO`).
#[must_use]
pub fn ruta_binario(repo: &Path, crudo: Option<&str>) -> Option<std::path::PathBuf> {
    if modo_de(crudo) != Ok(Modo::Binario) {
        return None;
    }
    let crudo = crudo.unwrap_or("");
    if crudo.ends_with(".pyz") {
        let ruta = std::path::PathBuf::from(crudo);
        if ruta.is_absolute() {
            return Some(ruta);
        }
        return Some(repo.join(ruta));
    }
    Some(repo.join("relay.pyz"))
}

/// The full entry set: hooks plus one-liners plus per-name stubs (parity
/// with `dist.install.entries`).
#[must_use]
pub fn entries(
    modo: Modo,
    adapters_dir: &Path,
    base: &Path,
    modulos: &[&str],
) -> BTreeMap<String, String> {
    let mut files = entradas_enganches(adapters_dir, base);
    files.extend(una_linea());
    let plantilla = match modo {
        Modo::Codigo => PY_ENTRY,
        Modo::Binario => PY_BINARIO,
    };
    for name in modulos {
        files.insert(
            format!("scripts/{name}.py"),
            plantilla.replace("{name}", name),
        );
    }
    files
}

/// Only the OpenCode entries: the JS loader plus the two plugins (parity
/// with `dist.install.entradas_plugins`).
#[must_use]
pub fn entradas_plugins(
    modo: Modo,
    adapters_dir: &Path,
    base: &Path,
    modulos: &[&str],
) -> BTreeMap<String, String> {
    entries(modo, adapters_dir, base, modulos)
        .into_iter()
        .filter(|(rel, _)| !rel.starts_with("scripts/"))
        .collect()
}

/// Project local config holding install data (parity with
/// `core.config.RUTA_LOCAL`; `relay` lives here, never versioned).
const RUTA_LOCAL: &str = ".agent-relay/local.toml";

/// Creates the parent dir of `path`, unless it is the bare file name.
pub(crate) fn asegurar_padre(path: &Path) -> Result<(), super::instalar::Error> {
    if let Some(padre) = path.parent() {
        if !padre.as_os_str().is_empty() {
            std::fs::create_dir_all(padre).map_err(|e| super::instalar::Error::Falla {
                paso: "escribir",
                detalle: format!("no se puede escribir {} ({e})", path.display()),
            })?;
        }
    }
    Ok(())
}

/// Declares `relay = "binario"` in the project local config (parity with
/// `dist.install.fija_modo_binario`, DIST-MODO).
///
/// Replaces the relay line when present, appends it otherwise, and ignores
/// the binary in git when the project already carries a `.gitignore`.
pub fn fija_modo_binario(project: &Path) -> Result<(), super::instalar::Error> {
    use super::instalar::Error;
    let toml = project.join(RUTA_LOCAL);
    let linea = "relay = \"binario\"\n";
    asegurar_padre(&toml)?;
    if toml.is_file() {
        let texto = std::fs::read_to_string(&toml).map_err(|e| Error::Falla {
            paso: "leer",
            detalle: format!("no se puede leer {} ({e})", toml.display()),
        })?;
        let mut sale = String::new();
        let mut vista = false;
        for l in texto.lines() {
            let es_relay = l
                .trim_start()
                .strip_prefix("relay")
                .is_some_and(|r| r.trim_start().starts_with('='));
            if es_relay {
                sale.push_str("relay = \"binario\"");
                vista = true;
            } else {
                sale.push_str(l);
            }
            sale.push('\n');
        }
        if !vista {
            sale.push_str(linea);
        }
        std::fs::write(&toml, sale).map_err(|e| Error::Falla {
            paso: "escribir",
            detalle: format!("no se puede escribir {} ({e})", toml.display()),
        })?;
    } else {
        std::fs::write(&toml, linea).map_err(|e| Error::Falla {
            paso: "escribir",
            detalle: format!("no se puede escribir {} ({e})", toml.display()),
        })?;
    }
    let gitignore = project.join(".gitignore");
    if gitignore.is_file() {
        let actual = std::fs::read_to_string(&gitignore).map_err(|e| Error::Falla {
            paso: "leer",
            detalle: format!("no se puede leer {} ({e})", gitignore.display()),
        })?;
        if !actual.contains("relay.pyz") {
            let mut texto = actual;
            if !texto.is_empty() && !texto.ends_with('\n') {
                texto.push('\n');
            }
            texto.push_str("relay.pyz\n");
            std::fs::write(&gitignore, texto).map_err(|e| Error::Falla {
                paso: "escribir",
                detalle: format!("no se puede escribir {} ({e})", gitignore.display()),
            })?;
        }
    }
    Ok(())
}
