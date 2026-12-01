"""MOTOR-AVANZAR, regla 1: entregado con línea y sin integrar → `lineas.integrate`.

El motor no duplica la acción: llama a la misma función que `dev_worktree.py
integrar`. Congelada, sesión activa o línea llena no son excepción: reintenta.
"""
from __future__ import annotations

from worktree import lines as lineas
from worktree.state import _ancestor, _commit, git

ORDEN = 10


def _espera(root: str, entry: dict, data: dict) -> bool:
    """True si `integrate` rechazaría por una condición pasajera (mismas funciones que él)."""
    if lineas._pr_de_linea(root, entry["linea"]) is not None and not lineas._corrige_devuelto(entry):
        return True
    try: lineas._idle(root, entry)
    except ValueError: return True
    ln = lineas.line(root, entry["linea"])
    if _ancestor(entry["project"], _commit(entry["project"], data["commit"]),
                 git(ln["directory"], "rev-parse", "HEAD")):
        return False
    return len([d for d in lineas.line_requests(root, entry["linea"]) if d.get("linea_integrada")]) >= lineas.TOPE_LINEA


def aplica(root: str, entry: dict, data: dict) -> bool:
    nombre = entry.get("linea")
    # Sin registro no hay destino que validar: `integrate` ya dirá que la línea no existe.
    if (data.get("status") != "delivered" or data.get("linea_integrada") or not nombre
            or lineas._line_path(root, nombre).is_file() and lineas.destino(root, nombre) is None
            or lineas.terminal_ticket(entry)):
        return False
    return not _espera(root, entry, data)


def avanzar(root: str, entry: dict, data: dict) -> None:
    lineas.integrate(root, data["id"], "")
