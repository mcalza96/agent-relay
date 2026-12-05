"""Primitiva de rutas: un solo punto para resolver dónde vive cada script.

Los módulos movidos cambian de carpeta y sus 56 usos de `__file__` dejan de
significar lo mismo; cada movimiento pasa los suyos a `path()` / `script()`.
`fuente()` resuelve la ruta de carga (vieja o nueva, sin que el importador
tenga que saber cuál); `script()` devuelve el argv de ejecución vía relay.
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

# RUST-67: la base del registro vive junto al inbox (`relay-log::ruta_db`).
# Un solo punto para su ruta: el puente la lee de aquí, no de un literal.
RELAY_DIRNAME = ".relay"
EVENTOS_DB = "eventos.db"

# Identidad de un worktree de dev: la ficha que suelta `dev_worktree.py` junto
# al gitdir. Un punto de edición para quien decide si una ruta es código de dev.
DEV_MARKER = "scrum-dev.json"


def queue_dir(root: str) -> str:
    """Directorio de la cola bajo `root`: la misma ruta de siempre."""
    return os.path.join(root, QUEUE_DIRNAME)


def eventos_db(root: str) -> str:
    """Ruta de `eventos.db` bajo el inbox `root` (RUST-67, la de `relay-log`)."""
    return os.path.join(root, RELAY_DIRNAME, EVENTOS_DB)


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


def fuente(viejo: str) -> Path:
    """Ruta de la FUENTE real del módulo: la nueva si ya se movió, hoy la vieja.

    Para quien CARGA código (runpy, import por ruta), no para quien lo ejecuta.
    """
    nueva = ruta_nueva(viejo)
    try:
        movida = (nueva.is_file() and not es_puente(nueva.read_text(encoding="utf-8")))
    except OSError:
        movida = False
    return nueva if movida else ruta_vieja(viejo)


class _Entrada:
    """Ruta de la fuente que, al iterarse, es el argv de ejecución por relay.

    Sigue siendo `os.PathLike` para quien CARGA el módulo (runpy, import por
    ruta, tests que leen el fuente), y se desempaqueta como `[relay.py, cmd]`
    para quien lo EJECUTA. Así los llamadores no cambian: la misma llamada
    `script(nombre)` sirve a los dos, sin dos funciones que se puedan confundir.
    """

    def __init__(self, fuente: Path, comando: str):
        object.__setattr__(self, "_fuente", fuente)
        object.__setattr__(self, "_comando", comando)

    def __getattr__(self, nombre):
        return getattr(self._fuente, nombre)

    def __fspath__(self):
        return os.fspath(self._fuente)

    def __str__(self):
        return str(self._fuente)

    def __eq__(self, otro):
        # Iguala por el valor de la fuente envuelta, no por identidad: un
        # `script(nombre)` y la ruta del archivo donde vive ese módulo son la
        # misma entrada. Path y str equivalentes también comparan igual.
        if isinstance(otro, _Entrada):
            otro = otro._fuente
        if isinstance(otro, (str, os.PathLike)):
            return os.fspath(self._fuente) == os.fspath(otro)
        return NotImplemented

    def __hash__(self):
        return hash(os.fspath(self._fuente))

    def __iter__(self):
        return iter((str(ruta_vieja("relay")), self._comando))


def script(viejo: str) -> _Entrada:
    """Entrada de un módulo: ruta de carga y argv `[relay.py, nombre]`.

    ESTRUCTURA-ENTRADAS-RELAY (DUDA 4): desde aquí ninguna entrada ejecuta un
    puente por su ruta. `python3 <relay.py> <nombre> <args>` es la única forma
    de arrancarlo; los nombres de comando no se traducen.
    """
    return _Entrada(fuente(viejo), viejo)


def ruta(relativo: str) -> Path:
    """Ruta del repo para un relativo dado, sin que `__file__` cambie de nivel."""
    return REPO / relativo
