//! Installed entries stay canonical (RUST-56): their contents and the check
//! that compares an installed entry with them.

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

/// JS loader every harness plugin shares (parity with `dist.install`).
pub const JS_LOADER: &str = r#"// Generado por relay install. Lógica en la skill.
import { homedir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
const skill = process.env.AGENT_RELAY_SKILL || join(homedir(), ".agents/skills/agent-relay");
export const load = (file) => import(pathToFileURL(join(skill, file)).href);
"#;

/// Project path of the OpenCode plugin that only carries the pointer.
pub const POINTER_PLUGIN: &str = ".opencode/plugin/agent-relay.js";

/// The pointer plugin: a definition that does nothing. OpenCode rejects a
/// default export without an `id` and a `setup` or `effect` function (#2556).
#[must_use]
pub fn pointer_plugin() -> String {
    format!(
        "export default {{\n  id: \"agent-relay\",\n  setup: async () => {{}},\n}}; // {PUNTERO}"
    )
}

/// Whether `text` is the pointer plugin as installs up to 0.5.2 wrote it.
/// OpenCode rejects it, but nothing else depends on it: the launcher keeps
/// accepting it, so updating relay never stops a project's launches, and the
/// next `relay install` replaces it.
#[must_use]
pub fn is_old_pointer_plugin(rel: &str, text: &str) -> bool {
    if rel != POINTER_PLUGIN {
        return false;
    }
    let esperado = format!("export default {{}}; // {PUNTERO}");
    relay_core::texto::normalizar_finales(text).trim()
        == relay_core::texto::normalizar_finales(&esperado).trim()
}

/// Entries that only carry the pointer: the project files plus the OpenCode
/// plugin.
pub fn una_linea() -> BTreeMap<String, String> {
    BTreeMap::from([
        ("AGENTS.md".to_string(), PUNTERO.to_string()),
        ("CLAUDE.md".to_string(), PUNTERO.to_string()),
        (POINTER_PLUGIN.to_string(), pointer_plugin()),
    ])
}

/// Stub loading the real source of one harness module (parity).
#[must_use]
pub fn stub(modulo: &str) -> String {
    format!(
        "// Generado por relay install. Lógica en la skill.\n\
         import {{ fileURLToPath }} from \"node:url\";\n\
         import {{ load }} from \"../lib/relay.js\";\n\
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
            salida.insert(format!("{familia}/lib/relay.js"), JS_LOADER.to_string());
            for nombre in nombres {
                let tallo = nombre.strip_suffix(".js").unwrap_or(&nombre);
                let modulo = format!("{nombre_adapters}/{}/{nombre}", &familia[1..]);
                salida.insert(format!("{familia}/plugin/{tallo}.js"), stub(&modulo));
            }
        }
    }
    if salida.is_empty() {
        let familia = ".opencode";
        salida.insert(format!("{familia}/lib/relay.js"), JS_LOADER.to_string());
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
/// every other entry compares whole-trimmed. An entry written before the
/// skill was renamed still counts: the migration leaves the old
/// `.agents/skills` name as a link to the new folder, so its path resolves,
/// and refusing it would stop every launch of a project until someone
/// reinstalls its entries.
#[must_use]
pub fn entrada_vigente(
    texto: Option<&str>,
    contenido: &str,
    es_proyecto: bool,
    puntero: &str,
) -> bool {
    let Some(texto) = texto else { return false };
    // A CRLF checkout (`core.autocrlf=true`) is the same entry as the LF
    // canonical content: normalize both sides before comparing.
    let texto = relay_core::texto::normalizar_finales(texto);
    let contenido = relay_core::texto::normalizar_finales(contenido);
    if es_proyecto {
        let puntero = relay_core::texto::normalizar_finales(puntero);
        return texto.lines().any(|l| l.trim() == puntero.trim());
    }
    let vieja = format!(
        "{}/{}",
        super::skill::SKILL_BASES[0],
        super::skill::SKILL_NAME_VIEJA
    );
    texto.trim() == contenido.trim()
        || texto.replace(&vieja, super::skill::SKILL_DIR_REL).trim() == contenido.trim()
}

/// Filename of the shared loader before it was renamed to `relay.js`.
/// Only the entry check below knows it, so a project installed with
/// the old filename keeps launching until the next install.
pub const LOADER_VIEJO: &str = "scrum.js";

/// Old relative path of a canonical loader entry (`<family>/lib/relay.js`).
#[must_use]
pub fn ruta_loader_vieja(rel: &str) -> Option<String> {
    rel.strip_suffix("/lib/relay.js")
        .map(|base| format!("{base}/lib/{LOADER_VIEJO}"))
}

/// Whether an entry written under the old loader filename still counts:
/// its content compares after undoing the old loader import path (the
/// old skill path is [`entrada_vigente`]'s own undo). Any other
/// difference still fails.
#[must_use]
pub fn entrada_vigente_loader_viejo(
    texto: &str,
    contenido: &str,
    es_proyecto: bool,
    puntero: &str,
) -> bool {
    let import_viejo = format!("../lib/{LOADER_VIEJO}");
    let normalizado =
        relay_core::texto::normalizar_finales(texto).replace(&import_viejo, "../lib/relay.js");
    entrada_vigente(Some(&normalizado), contenido, es_proyecto, puntero)
}

/// The full entry set: hooks plus one-liners. No `scripts/*.py` shortcuts:
/// the native `relay` binary offers `inbox`, `focus` and
/// `gestion` itself (INSTALL-SIN-ATAJOS-PY).
#[must_use]
pub fn entries(adapters_dir: &Path, base: &Path) -> BTreeMap<String, String> {
    let mut files = entradas_enganches(adapters_dir, base);
    files.extend(una_linea());
    files
}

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
