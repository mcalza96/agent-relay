"""Carril extra de entregas: la regla pura de cupos del drenador del gate.

Los merges solo ocupan `concurrencia`; el cupo `carril` lo toma una entrega
solo mientras hay un merge corriendo. Sin merge rige el tope de siempre, así
que activar el carril no cambia la conducta actual. `queue.py` solo llama
acá: ni un cupo escrito dos veces ni estado propio.
"""
from __future__ import annotations

import core.thresholds as umbrales  # lector único de la config de máquina


def cupo() -> int:
    """Tope del carril: 0 lo apaga; ausente o inválido, default 1 (fail-closed)."""
    try:
        return max(0, int(umbrales.gate_carril_entrega_efectiva()))
    except (AttributeError, TypeError, ValueError):
        return max(0, int(getattr(umbrales, "gate_carril_entrega", 1)))


def reclamable(pedidos, concurrencia, carril, clave=None):
    """El encolado que puede reclamarse, o None. No muta `pedidos`.

    `clave` es la prioridad del llamador (merge antes, bug antes, FIFO). El
    orden de los cupos es decisión de esta función, no de la cola.
    """
    corriendo = [p for p in pedidos if p.get("estado") == "corriendo"]
    merges = sum(1 for p in corriendo if p.get("tipo") == "merge")
    tope = concurrencia + (carril if merges else 0)
    ordenados = sorted((p for p in pedidos if p.get("estado") == "encolado"),
                       key=clave or (lambda p: p.get("seq", 0)))
    for pedido in ordenados:
        if pedido.get("tipo") == "merge":
            if merges < concurrencia:
                return pedido
        elif len(corriendo) < tope:
            return pedido
    return None
