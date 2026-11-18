#!/usr/bin/env python3
"""Instala entradas mínimas; nunca copia la implementación. --check detecta réplicas."""
import argparse
import os
import re
from pathlib import Path

from gestion import raiz_gestion

# Módulos que en modo auto-hospedado (D-12) viven como fuentes versionadas en el
# propio repo en vez de como stubs que cargan la skill.
MODULOS_FUENTE = ("inbox", "focus", "archivar", "gestion")

# Claves de configuración local que autorizan el modo auto-hospedado. Se leen
# solo del entorno y del .scrum.toml local del lanzador; ningún ticket puede
# activarlas (prepare nunca mira entry para esto).
_AUTO_RE = re.compile(r"^\s*(?:auto[_-]?hospedado|self[_-]?hosted)\s*=\s*(.+?)\s*(?:#.*)?$")
_AUTO_SI = {"1", "true", "sí", "si", "yes", "on"}

JS_LOADER = '''// Generado por scrum-kanban-agents/scripts/install.py. Lógica en la skill.
import { homedir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
const skill = process.env.SCRUM_SKILL || join(homedir(), ".agents/skills/scrum-kanban-agents");
export const load = (file) => import(pathToFileURL(join(skill, file)).href);
'''
PY_ENTRY = '''#!/usr/bin/env python3
# Generado por scrum-kanban-agents/scripts/install.py. Lógica en la skill.
import os as _os
import runpy as _runpy
import sys as _sys
_skill = _os.environ.get("SCRUM_SKILL", _os.path.expanduser("~/.agents/skills/scrum-kanban-agents"))
_sys.path.insert(0, _os.path.join(_skill, "scripts"))
globals().update(_runpy.run_path(_os.path.join(_skill, "scripts", "{name}.py"), run_name=__name__))
'''


def entries():
    files = {".opencode/lib/scrum.js": JS_LOADER}
    for name in ("inbox", "guard"):
        factory = "create" + name.title()
        files[f".opencode/plugin/{name}.js"] = f'''// Generado por scrum-kanban-agents/scripts/install.py. Lógica en la skill.
import {{ fileURLToPath }} from "node:url";
import {{ load }} from "../lib/scrum.js";
const {{ {factory} }} = await load("adapters/opencode/{name}.js");
export default {factory}(fileURLToPath(new URL("../../", import.meta.url)));
'''
    for name in ("inbox", "focus", "archivar", "gestion"):
        files[f"scripts/{name}.py"] = PY_ENTRY.format(name=name)
    return files


def skill_dir() -> Path:
    """Carpeta de la skill instalada (la que cargan los stubs en runtime)."""
    env = os.environ.get("SCRUM_SKILL", "").strip()
    if env:
        return Path(env).expanduser()
    return Path(os.path.expanduser("~/.agents/skills/scrum-kanban-agents"))


def modo_auto_hospedado(project) -> bool:
    """Modo auto-hospedado (D-12): el repo lanza con sus propias fuentes.

    Solo lo autoriza la configuración local del lanzador: variable de entorno
    SCRUM_SELF_HOSTED o clave auto_hospedado en el .scrum.toml local. Recibe
    solo la ruta del proyecto; nunca el ticket ni el entry, así que ningún
    ticket puede activarlo.
    """
    valor = os.environ.get("SCRUM_SELF_HOSTED", "").strip().lower()
    if valor in _AUTO_SI:
        return True
    base = Path(project)
    for nombre in ("scrum.toml", ".scrum.toml"):
        try:
            texto = (base / nombre).read_text(encoding="utf-8")
        except OSError:
            continue
        for linea in texto.splitlines():
            m = _AUTO_RE.match(linea)
            if m and m.group(1).strip().strip("\"'").lower() in _AUTO_SI:
                return True
    return False


def contenido_fuente(name: str) -> str | None:
    """Fuente versionada de la skill instalada para scripts/{name}.py, o None."""
    try:
        return (skill_dir() / "scripts" / f"{name}.py").read_text(encoding="utf-8")
    except OSError:
        return None


def entradas_plugins() -> dict:
    """Solo las entradas de OpenCode: el loader JS y los dos plugins."""
    return {relative: content for relative, content in entries().items()
            if not relative.startswith("scripts/")}


def install(project, check=False, replace=False):
    errors = []
    auto = modo_auto_hospedado(project)
    for relative, content in entries().items():
        path = Path(project) / relative
        old = path.read_text() if path.exists() else None
        if old == content:
            continue
        if auto and relative.startswith("scripts/") and relative[8:-3] in MODULOS_FUENTE:
            fuente = contenido_fuente(relative[8:-3])
            if fuente is not None and old == fuente:
                continue
        if check or (old is not None and "Generado por scrum-kanban-agents/scripts/install.py" not in old and not replace):
            errors.append(relative)
            continue
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content)
    # El antiguo helper solo servía a las copias de los plugins.
    legacy = Path(project) / ".opencode/lib/gestion.js"
    if legacy.exists():
        if not check and replace:
            legacy.unlink()
        else:
            errors.append(str(legacy.relative_to(project)))
    replicas = Path(raiz_gestion(str(project))) / "adapters/opencode"
    if replicas.exists():
        errors.extend(str(p) for p in replicas.rglob("*") if p.is_file())
    return errors


if __name__ == "__main__":
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("project", type=Path)
    ap.add_argument("--check", action="store_true")
    ap.add_argument("--replace", action="store_true", help="reemplaza implementaciones antiguas ya revisadas")
    args = ap.parse_args()
    errors = install(args.project.resolve(), args.check, args.replace)
    if errors:
        ap.exit(1, "Entradas ausentes o replicadas: " + ", ".join(errors) + "\n")
    print("OK: entradas canónicas" + (" verificadas" if args.check else " instaladas"))
