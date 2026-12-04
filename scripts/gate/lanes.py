"""Carril extra de entregas: la regla pura de cupos del drenador del gate.

Puente (RUST-41): la misma API pública; la regla vive en
`relay gate --payload-json` (`carril.cupo`, `carril.reclamar`) y aquí solo
se ordena con la clave del llamador y se traduce el pedido elegido.
"""
from __future__ import annotations

import core.thresholds as umbrales  # lector único de la config de máquina


def _llamar(carga: dict) -> dict:
    from core import rust_puente
    return rust_puente.llamar("gate", carga)


def cupo() -> int:
    """Tope del carril: 0 lo apaga; ausente o inválido, default 1 (fail-closed)."""
    try:
        efectivo = max(0, int(umbrales.gate_carril_entrega_efectiva()))
    except (AttributeError, TypeError, ValueError):
        efectivo = max(0, int(getattr(umbrales, "gate_carril_entrega", 1)))
    return int(_llamar({"op": "carril.cupo", "valor": efectivo, "defecto": 1})["cupo"])


def reclamable(pedidos, concurrencia, carril, clave=None):
    """El encolado que puede reclamarse, o None. No muta `pedidos`.

    `clave` es la prioridad del llamador (merge antes, bug antes, FIFO). El
    orden de los cupos lo decide esta función con esa clave y el puente solo
    traduce el id elegido al pedido.
    """
    ordenados = sorted((p for p in pedidos if p.get("estado") == "encolado"),
                       key=clave or (lambda p: p.get("seq", 0)))
    elegido = _llamar({"op": "carril.reclamar",
                       "pedidos": [{"id": p.get("id"), "estado": p.get("estado"),
                                    "tipo": p.get("tipo"), "seq": p.get("seq", 0)}
                                   for p in pedidos],
                       "concurrencia": concurrencia, "carril": carril,
                       "orden": [p.get("id") for p in ordenados]})["id"]
    if elegido is None:
        return None
    return next((p for p in ordenados if p.get("id") == elegido), None)


def main(argv=None) -> int:
    """El puente de una línea llama a main(argv) al correr como script."""
    return 0
