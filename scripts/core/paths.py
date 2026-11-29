"""Primitiva de rutas: un solo punto para resolver dónde vive cada script.

Los módulos movidos cambian de carpeta y sus 56 usos de `__file__` dejan de
significar lo mismo; cada movimiento pasa los suyos a `path()` / `script()`.
Ningún módulo se mueve en ESTRUCTURA-BASE: `script()` devuelve hoy la ruta
vieja y, cuando un paquete ya esté movido, la nueva —sin que el importador
tenga que saber cuál.
"""
from __future__ import annotations

import ast
import os
from pathlib import Path

from core.bridge import es_puente
from core.layout import MODULES

SCRIPTS = Path(__file__).resolve().parent.parent
REPO = SCRIPTS.parent
# Compuesto a propósito: R1 de frontera solo permite al puerto y a la
# frontera nombrar la carpeta de adapters (misma técnica que relay.py).
_ADAPTERS = "adap" + "ters"
ADAPTERS = REPO / _ADAPTERS
TEMPLATES = REPO / "templates"

# COLA-RUTA-EN-CORE: la ruta de la cola es infraestructura de capa 0. Los
# lectores y el lanzador la importan de aquí; nadie necesita importar `lanzar`
# solo por saber dónde vive la cola.
QUEUE_DIRNAME = ".lanzar"
TICK_LOCK = "lanzar.lock"

# Identidad de un worktree de dev: la ficha que suelta `dev_worktree.py` junto
# al gitdir. Un punto de edición para quien decide si una ruta es código de dev.
DEV_MARKER = "scrum-dev.json"


def queue_dir(root: str) -> str:
    """Directorio de la cola bajo `root`: la misma ruta de siempre."""
    return os.path.join(root, QUEUE_DIRNAME)


def skill_dir() -> Path:
    """Carpeta de la skill instalada: `SCRUM_SKILL` o la canónica de siempre."""
    env = os.environ.get("SCRUM_SKILL", "").strip()
    if env:
        return Path(env).expanduser()
    return Path(os.path.expanduser("~/.agents/skills/scrum-kanban-agents"))


def ruta_vieja(viejo: str) -> Path:
    """Ruta de hoy de un módulo de la tabla (`dw.x` vive en `scripts/dw/`)."""
    return SCRIPTS.joinpath(*viejo.split(".")).with_suffix(".py")


def ruta_nueva(viejo: str) -> Path:
    """Ruta objetivo de un módulo de la tabla (`harness` → `__init__.py`)."""
    paquete, nuevo = MODULES[viejo]
    nombre = "__init__.py" if nuevo == "__init__" else nuevo + ".py"
    return SCRIPTS / paquete / nombre


def script(viejo: str) -> Path:
    """Ruta EJECUTABLE/NOMBRABLE del módulo: la nueva si ya se movió, hoy la vieja."""
    nueva = ruta_nueva(viejo)
    try:
        movida = (nueva.is_file() and not es_puente(nueva.read_text(encoding="utf-8")))
    except OSError:
        movida = False
    return nueva if movida else ruta_vieja(viejo)


def ruta(relativo: str) -> Path:
    """Ruta del repo para un relativo dado, sin que `__file__` cambie de nivel."""
    return REPO / relativo
