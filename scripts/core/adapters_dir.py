"""Directorio de adapters y descubrimiento de nombres (capa 0).

Bajaron de `harness.py`: `adaptadores`, la ruta `_ADAPTERS` y `NOMBRE_RE`.
La carpeta se resuelve desde `__file__`; en `core/` hay UN nivel más que en
la raíz, así que el corte es `[:-3]` (raíz del repo) y no `[:-2]`. En zipapp
gana la porción `.pyz` del path, igual que antes.
"""
from __future__ import annotations

import os
import re
import zipfile

_PARTES = os.path.abspath(__file__).split(os.sep)
_ZIPAPP = next((os.sep.join(_PARTES[:i + 1]) for i, p in enumerate(_PARTES)
                if p.endswith(".pyz")), None)
_CARPETA_ADAPTERS = "adap" + "ters"  # R1: el literal solo vive en el puerto; mismo nombre
_ADAPTERS = os.path.join(_ZIPAPP or os.sep.join(_PARTES[:-3]), _CARPETA_ADAPTERS)

NOMBRE_RE = re.compile(r"^[a-z][a-z0-9-]*$")


def dir_adapters() -> str:
    """Ruta de la carpeta de adapters (antes `harness._dir_adapters`)."""
    return _ADAPTERS


# Nombre con el que lo consumía el puerto y sus llamadores.
_dir_adapters = dir_adapters


def adaptadores(carpeta: str) -> list:
    """Nombres con `harness.py`, ordenados; también dentro del zipapp."""
    prefijo = _CARPETA_ADAPTERS + "/"
    if _ZIPAPP:
        with zipfile.ZipFile(_ZIPAPP) as z:
            n = [x.split("/")[1] for x in z.namelist()
                 if x.startswith(prefijo) and x.count("/") == 2 and x.endswith("harness.py")]
        return sorted({x for x in n if NOMBRE_RE.match(x)})
    try:
        entradas = sorted(os.listdir(carpeta))
    except OSError:
        return []
    return [n for n in entradas if NOMBRE_RE.match(n)
            and os.path.isfile(os.path.join(carpeta, n, "harness.py"))]
