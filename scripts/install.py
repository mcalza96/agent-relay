#!/usr/bin/env python3
"""Instala entradas mínimas; nunca copia la implementación. --check detecta réplicas."""
import argparse
import os
from pathlib import Path

from gestion import raiz_gestion

# Módulos que en modo auto-hospedado (D-12) viven como fuentes versionadas en el
# propio repo en vez de como stubs que cargan la skill.
MODULOS_FUENTE = ("inbox", "focus", "archivar", "gestion")

# Rutas de checkouts autorizados por el dueño para el modo auto-hospedado.
# Se leen solo del entorno del lanzador; ningún archivo versionado del
# proyecto autoriza el modo (E1) y un "true" global no autoriza nada (E2).
# Solo autoriza el checkout cuya ruta está listada (E2).
_VALORES_BOOLEANOS = {"1", "true", "sí", "si", "yes", "on"}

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


def _separar_rutas(crudo: str) -> list:
    """Parte el valor en rutas sin romper la letra de unidad (E4, D-8).

    Separa por ",", ";" o salto de línea, y por ":" salvo cuando es el
    ":" de una unidad Windows (un token de una sola letra seguido de
    "\" o "/", p. ej. el ":" de "C:\\Users\\equipo\\agent-relay").
    """
    partes, actual = [], ""
    for i, c in enumerate(crudo):
        if c in ",;\n":
            partes.append(actual)
            actual = ""
        elif c == ":":
            nucleo = actual.lstrip(" \t\"'")
            if (len(nucleo) == 1 and nucleo.isalpha()
                    and i + 1 < len(crudo) and crudo[i + 1] in "\\/"):
                actual += c
            else:
                partes.append(actual)
                actual = ""
        else:
            actual += c
    partes.append(actual)
    return partes


def modo_auto_hospedado(project) -> bool:
    """Modo auto-hospedado (D-12): el repo lanza con sus propias fuentes.

    Solo lo autoriza la configuración local del lanzador: la variable de
    entorno SCRUM_SELF_HOSTED debe listar la ruta del checkout autorizado
    (una ruta única basta; varias se separan por ",", ";" o ":", sin
    partir nunca el ":" de una letra de unidad como C:\\). Recibe solo la
    ruta del proyecto; nunca el ticket ni el entry, así que ningún ticket
    puede activarlo. Ningún archivo versionado del proyecto autoriza el
    modo (E1) y un valor global como "true" no autoriza ningún checkout
    (E2).
    """
    try:
        esperado = str(Path(project).resolve())
    except OSError:
        return False
    crudo = os.environ.get("SCRUM_SELF_HOSTED", "")
    partes = _separar_rutas(crudo)
    for parte in partes:
        token = parte.strip().strip("\"'")
        if not token or token.lower() in _VALORES_BOOLEANOS:
            continue
        try:
            candidato = str(Path(token).expanduser().resolve())
        except OSError:
            continue
        if candidato == esperado:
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
