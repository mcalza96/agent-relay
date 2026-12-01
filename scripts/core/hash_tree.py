"""Hash del árbol generado `.agent-relay/`: una sola regla para todo el núcleo.

Antes `cli/relay.py` y `messaging/vigil_alarms.py` tenían la misma regla copiada;
la copia de `vigil_alarms` olvidaba el `sorted()` y calculaba un hash falso que
mandaba un `[bloqueo]` al PO apenas se mergeaba (M-2366). La función y su lista
de archivos viven aquí: los dos llamadores importan, ninguno copia.
"""
from __future__ import annotations

import hashlib
from pathlib import Path

ARCHIVOS_GENERADOS = ("README.md", "ORG.md", "FLUJO.md")


def hash_archivos(project) -> str | None:
    """Hash del árbol generado vigente, o None si falta algún archivo."""
    base = Path(project) / ".agent-relay"
    rutas = [base / nombre for nombre in sorted(ARCHIVOS_GENERADOS)]
    if not all(ruta.is_file() for ruta in rutas):
        return None
    suma = hashlib.sha256()
    for ruta in rutas:
        suma.update(ruta.read_text(encoding="utf-8").encode("utf-8"))
        suma.update(b"\x00")
    return suma.hexdigest()
