"""MOTOR-AVANZAR, regla 2: integrado con línea y sin PR → abrir y registrar.

Solo cuando todos los pedidos vivos de la línea están integrados: así el motor no
congela la línea con un pedido en vuelo. `abrir_pr` empuja y crea (o reutiliza)
la PR; el registro usa la misma primitiva que `registrar-pr --linea`, sin suites
nuevas si el gate de entrega ya sirve. Push, `gh` o `register_pr` que rechazan
son `ValueError`: el motor los convierte en una sola excepción con su `[encargo]`.
"""
from __future__ import annotations

from . import abrir_pr, nucleo, registro

ORDEN = 20


def _pendientes(root: str, linea: str) -> list[str]:
    """Pedidos vivos de la línea que aún no están integrados."""
    return [pid for pid, data, _ in nucleo.recibos(root)
            if data.get("linea") == linea and data.get("status") not in nucleo.FINAL
            and not data.get("linea_integrada")]


def aplica(root: str, entry: dict, data: dict) -> bool:
    return (data.get("status") == "delivered" and bool(data.get("linea_integrada"))
            and not data.get("pr") and bool(entry.get("linea"))
            and not _pendientes(root, entry["linea"]))


def avanzar(root: str, entry: dict, data: dict) -> None:
    pr, sha = abrir_pr.asegurar(root, entry["linea"])
    registro.register_pr(root, data["id"], pr, sha, via_linea=True)
