"""MOTOR-AVANZAR, regla 1: entregado con línea y sin integrar → `lineas.integrate`.

El motor no duplica la acción: llama a la misma función que `dev_worktree.py
integrar`. Una línea congelada, una sesión del dev aún activa o una línea llena
no son excepción: la regla no aplica y el siguiente despertar reintenta.
"""
from __future__ import annotations

from . import lineas
from .nucleo import _ancestor, _commit, git

ORDEN = 10


def _espera(root: str, entry: dict, data: dict) -> bool:
    """True si `integrate` rechazaría por una condición pasajera (mismas funciones que él)."""
    nombre = entry["linea"]
    if lineas._pr_de_linea(root, nombre) is not None and not lineas._corrige_devuelto(entry):
        return True
    try:
        lineas._idle(root, entry)
    except ValueError:
        return True
    ln = lineas.line(root, nombre)
    tip = _commit(entry["project"], data["commit"])
    if _ancestor(entry["project"], tip, git(ln["directory"], "rev-parse", "HEAD")):
        return False
    llenos = [d for d in lineas._line_requests(root, nombre) if d.get("linea_integrada")]
    return len(llenos) >= lineas.TOPE_LINEA


def aplica(root: str, entry: dict, data: dict) -> bool:
    return (data.get("status") == "delivered" and not data.get("linea_integrada")
            and bool(entry.get("linea")) and not _espera(root, entry, data))


def avanzar(root: str, entry: dict, data: dict) -> None:
    lineas.integrate(root, data["id"], "")
