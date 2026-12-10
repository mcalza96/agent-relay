//! The canonical entries of a project and their check (RUST-91A-LANZADOR
//! L3): ports `dist/install.entries` and the `check=True` half of
//! `install`. The launcher refuses to create a worktree while any entry is
//! stale. Paths that depend on the config (the `relay.pyz` of a binary
//! project, the gestion folder) come from the caller.

use crate::entradas::{adapter_mark, entrada_vigente};
use std::collections::BTreeMap;
use std::path::Path;

pub const PUNTERO: &str =
    "Ver .agent-relay/README.md (agent-relay: skill, registro, ORG y FLUJO).\n";
/// `core.layout.ENTRADAS`.
pub const ENTRADAS: [&str; 4] = ["inbox", "focus", "archivar", "gestion"];
const DEL_PROYECTO: [&str; 2] = ["AGENTS.md", "CLAUDE.md"];

const JS_LOADER: &str = "// Generado por relay install. Lógica en la skill.
import { homedir } from \"node:os\";
import { join } from \"node:path\";
import { pathToFileURL } from \"node:url\";
const skill = process.env.SCRUM_SKILL || join(homedir(), \".agents/skills/scrum-kanban-agents\");
export const load = (file) => import(pathToFileURL(join(skill, file)).href);
";

const PY_ENTRY: &str = "#!/usr/bin/env python3
# Generado por relay install. Lógica en la skill.
import os as _os
import runpy as _runpy
import sys as _sys
_skill = _os.environ.get(\"SCRUM_SKILL\", _os.path.expanduser(\"~/.agents/skills/scrum-kanban-agents\"))
_sys.path.insert(0, _os.path.join(_skill, \"scripts\"))
from core import paths as _paths
globals().update(_runpy.run_path(str(_paths.script(\"{name}\")), run_name=__name__))
";

const PY_BINARIO: &str = "#!/usr/bin/env python3
# Generado por relay init en modo binario. Ejecuta el binario del proyecto.
import os as _os
import sys as _sys
_pyz = _os.path.join(_os.path.dirname(_os.path.abspath(__file__)), \"..\", \"relay.pyz\")
_os.execv(_sys.executable, [_sys.executable, _pyz, \"{name}\", *_sys.argv[1:]])
";

fn stub(modulo: &str) -> String {
    format!(
        "// Generado por relay install. Lógica en la skill.\n\
         import {{ fileURLToPath }} from \"node:url\";\n\
         import {{ load }} from \"../lib/scrum.js\";\n\
         const {{ crear }} = await load(\"{modulo}\");\n\
         export default crear(fileURLToPath(new URL(\"../../\", import.meta.url)));\n"
    )
}

/// `entradas_enganches`: the loader and one stub per `.js` of each adapter
/// carrying the [`adapter_mark`] (`hook.js` excluded); the opencode pair when
/// there is no adapters folder (bundle).
fn enganches(adapters: &Path) -> BTreeMap<String, String> {
    let mut salida = BTreeMap::new();
    let nombre = adapters
        .file_name()
        .map_or_else(|| "adapters".into(), |n| n.to_string_lossy().to_string());
    let mut carpetas: Vec<_> = std::fs::read_dir(adapters)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| adapter_mark(p).is_file())
        .collect();
    carpetas.sort();
    for carpeta in carpetas {
        let fam = carpeta
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let mut js: Vec<String> = std::fs::read_dir(&carpeta)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.ends_with(".js") && n != "hook.js")
            .collect();
        js.sort();
        if js.is_empty() {
            continue;
        }
        salida.insert(format!(".{fam}/lib/scrum.js"), JS_LOADER.to_string());
        for n in js {
            let stem = n.trim_end_matches(".js");
            salida.insert(
                format!(".{fam}/plugin/{stem}.js"),
                stub(&format!("{nombre}/{fam}/{n}")),
            );
        }
    }
    if salida.is_empty() {
        salida.insert(".opencode/lib/scrum.js".into(), JS_LOADER.to_string());
        for n in ["guard", "inbox"] {
            salida.insert(
                format!(".opencode/plugin/{n}.js"),
                stub(&format!("{nombre}/opencode/{n}.js")),
            );
        }
    }
    salida
}

/// `entries(modo, adapters_dir)`: relative path → canonical content.
#[must_use]
pub fn entradas(binario: bool, adapters: &Path) -> BTreeMap<String, String> {
    let mut files = enganches(adapters);
    for r in DEL_PROYECTO {
        files.insert(r.into(), PUNTERO.into());
    }
    files.insert(
        ".opencode/plugin/agent-relay.js".into(),
        format!("export default {{}}; // {PUNTERO}"),
    );
    let plantilla = if binario { PY_BINARIO } else { PY_ENTRY };
    for n in ENTRADAS {
        files.insert(format!("scripts/{n}.py"), plantilla.replace("{name}", n));
    }
    files
}

/// What the check needs besides the project.
pub struct Instalacion<'a> {
    pub adapters: &'a Path,
    /// `Some(path)` in binary mode (`ruta_binario`).
    pub pyz: Option<&'a Path>,
    pub binario: bool,
    pub auto_hospedado: bool,
    pub gestion: &'a Path,
}

/// `install(project, check=True)`: the stale entries, empty when canonical.
#[must_use]
pub fn errores(project: &Path, i: &Instalacion) -> Vec<String> {
    let mut errores = Vec::new();
    for (rel, contenido) in entradas(i.binario, i.adapters) {
        let viejo = std::fs::read_to_string(project.join(&rel)).ok();
        if entrada_vigente(
            viejo.as_deref(),
            &contenido,
            DEL_PROYECTO.contains(&rel.as_str()),
            PUNTERO,
        ) {
            continue;
        }
        let fuente = rel
            .strip_prefix("scripts/")
            .and_then(|r| r.strip_suffix(".py"));
        if i.auto_hospedado && fuente.is_some_and(|f| ENTRADAS.contains(&f)) {
            continue;
        }
        errores.push(rel);
    }
    if i.binario && !i.pyz.is_some_and(Path::is_file) {
        let p = i
            .pyz
            .map_or_else(|| "relay.pyz".into(), |p| p.to_string_lossy().to_string());
        errores.push(format!("{p} (falta: instala con el pyz)"));
    }
    if project.join(".opencode/lib/gestion.js").exists() {
        errores.push(".opencode/lib/gestion.js".into());
    }
    let nombre = i.adapters.file_name().unwrap_or_default();
    let copias = i.gestion.join(nombre);
    let mut pila = vec![copias];
    while let Some(d) = pila.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                pila.push(p);
            } else {
                errores.push(p.to_string_lossy().to_string());
            }
        }
    }
    errores
}

/// Real source of each entry in the skill that is still Python
/// (`installation.ruta_fuente`). `focus` and `archivar` went native in
/// RUST-70-STATUS, `mailbox` in RUST-93B2-HUBS: their sources no longer
/// exist, so they are not compared.
pub const FUENTES: [&str; 1] = ["scripts/core/config.py"];

fn en_commit(project: &Path, sha: &str, rel: &str) -> Option<String> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(project)
        .args(["show", &format!("{sha}:{rel}")])
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn commiteada(rel: &str) -> String {
    format!("la entrada canónica debe estar commiteada en main: {rel}")
}

/// `_validar_base_consumidor`: every canonical entry committed in `main`.
pub fn validar_consumidor(
    project: &Path,
    main: &str,
    binario: bool,
    adapters: &Path,
) -> Result<(), String> {
    for (rel, contenido) in entradas(binario, adapters) {
        let texto = en_commit(project, main, &rel).ok_or_else(|| commiteada(&rel))?;
        if !entrada_vigente(
            Some(&texto),
            &contenido,
            DEL_PROYECTO.contains(&rel.as_str()),
            PUNTERO,
        ) {
            return Err(commiteada(&rel));
        }
    }
    Ok(())
}

/// `_validar_base_auto_hospedada`: plugins against the base commit, and the
/// installed skill's sources equal to `origin/main` (a skill lagging main is
/// refused, not a mailbox changed in the ticket).
pub fn validar_auto_hospedada(
    project: &Path,
    base: &str,
    main: &str,
    adapters: &Path,
    skill: &Path,
) -> Result<(), String> {
    for (rel, contenido) in entradas(false, adapters)
        .into_iter()
        .filter(|(r, _)| !r.starts_with("scripts/"))
    {
        let texto = en_commit(project, base, &rel);
        if !entrada_vigente(
            texto.as_deref(),
            &contenido,
            DEL_PROYECTO.contains(&rel.as_str()),
            PUNTERO,
        ) {
            return Err(commiteada(&rel));
        }
    }
    for rel in FUENTES {
        let fuente = std::fs::read_to_string(skill.join(rel))
            .map_err(|_| "sin skill instalada no se valida el modo auto-hospedado".to_string())?;
        if en_commit(project, main, rel).unwrap_or_default().trim() != fuente.trim() {
            return Err(format!("la skill está desfasada de origin/main: {rel}"));
        }
    }
    Ok(())
}
