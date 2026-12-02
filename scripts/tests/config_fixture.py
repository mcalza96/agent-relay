"""ESTRUCTURA-CONFIG-UNICA: único punto por el que una fixture escribe config.

Liviano a propósito (solo pathlib): lo importan tests unitarios que no deben
cargar `worktree_fixture`. Crea `.agent-relay/` y devuelve la ruta, así el
mismo helper sirve para escribir, leer, borrar o hacer `git add`.
"""
from pathlib import Path

RUTA_LOCAL = ".agent-relay/local.toml"
RUTA_PROYECTO = ".agent-relay/proyecto.toml"


def config_local(proyecto):
    """Ruta de `local.toml` de una fixture, con su carpeta ya creada."""
    destino = Path(proyecto) / RUTA_LOCAL
    destino.parent.mkdir(parents=True, exist_ok=True)
    return destino


def config_proyecto(proyecto):
    """Ruta de `proyecto.toml` de una fixture, con su carpeta ya creada."""
    destino = Path(proyecto) / RUTA_PROYECTO
    destino.parent.mkdir(parents=True, exist_ok=True)
    return destino


def escribir_config(proyecto, texto, *, nombre=RUTA_LOCAL, modo="w"):
    """Escribe config de fixture por el helper único; devuelve la ruta."""
    destino = config_proyecto(proyecto) if nombre == RUTA_PROYECTO else config_local(proyecto)
    with open(destino, modo, encoding="utf-8") as f:
        f.write(texto)
    return destino
