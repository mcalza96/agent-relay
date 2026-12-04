#!/usr/bin/env python3
"""BORRA-PYTHON: cada PR de epic-rust borra su Python o declara el puente.

La tabla «legado → destino» es dato (PLAN §2.2); este módulo solo la aplica
sobre el diff de la PR. Vive aparte para no crecer `register.py`, cuyo tope R5
está congelado en `frontera.txt` y solo puede achicarse.
"""
from __future__ import annotations

from pathlib import Path
import json
import re

from worktree.state import _ruta_ticket, git

_TABLA_LEGADO = Path(__file__).with_name("tabla_legado_destino.json")


def _tabla_borra_python() -> dict:
    """Tabla como dato: la consume `register_pr` y, después, `relay-pedido`."""
    return json.loads(_TABLA_LEGADO.read_text(encoding="utf-8"))


def _puente_declarado(entry: dict) -> bool:
    """`queda como puente: <motivo>` en el ticket exime del borrado en esa PR."""
    ruta = _ruta_ticket(entry)
    if ruta is None:
        return False
    try:
        texto = ruta.read_text(encoding="utf-8", errors="replace")
    except OSError:
        return False
    return bool(re.search(r"(?mi)^\s*[-*]?\s*queda como puente:\s*\S", texto))


def _exigir_borra_python(entry: dict, project: str, main: str, head: str,
                         archivos: list[str], tabla: dict | None = None) -> None:
    """Tocar un legado obliga a borrar su Python y sus tests en la misma PR.

    Solo mira filas sin `excepcion` (ticket dueño vivo) ni `quedan`
    (adapters/JS/sh). El mensaje nombra las rutas exactas que faltan borrar.
    """
    tabla = _tabla_borra_python() if tabla is None else tabla
    tocados = set(archivos)
    filas = [f for f in tabla.get("filas", [])
             if not f.get("excepcion") and not f.get("quedan")
             and (f["legado"] in tocados
                  or any(a.startswith(f["legado"].rstrip("/") + "/") for a in tocados))]
    if not filas or _puente_declarado(entry):
        return
    borrados = {l for l in git(project, "diff", "--diff-filter=D", "--name-only",
                               "--no-renames", f"{main}...{head}").splitlines() if l.strip()}
    faltan = [p for f in filas for p in f.get("borrar", []) if p not in borrados]
    if faltan:
        raise ValueError(
            "registrar-pr no registra: toca el legado "
            f"{', '.join(sorted(f['legado'] for f in filas))} sin borrar su Python; "
            f"borra en esta PR {', '.join(dict.fromkeys(faltan))} "
            "o declara `queda como puente: <motivo>` en el ticket; no se corre el gate")
