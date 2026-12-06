#!/usr/bin/env python3
"""Parser puro de filas de STATUS: ya no cierra ni abre archivos (STATUS-UN-RECORRIDO).

Puente fino (RUST-64): `ticket_de_pedido` y `pm_de_pedido` viven en
`relay rules` (`trailer.*`); `TICKET_RE`, `CELDA` y `_celdas` siguen aquí
porque `status.py` y `audit.py` los usan por fila en cada pasada
(RUST-70-STATUS los porta con el resto del tablero).
"""
import re

from core import rust_puente

TICKET_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]*$")
CELDA = re.compile(r"(?<!\\)\|")  # la fila puede traer \| escapados


def ticket_de_pedido(pedido_id: str) -> str | None:
    """El ticket es el prefijo del id en la cola de `inbox` antes del primer `--`."""
    return rust_puente.llamar("rules", {"op": "trailer.ticket_de_pedido",
                                        "id": pedido_id or ""})["ticket"]


def pm_de_pedido(pedido_id: str) -> str | None:
    """El PM es el segundo segmento del id en la cola de `inbox`."""
    return rust_puente.llamar("rules", {"op": "trailer.pm_de_pedido",
                                        "id": pedido_id or ""})["pm"]


def _celdas(linea: str) -> list[str] | None:
    texto = linea.strip()
    if not texto.startswith("|"):
        return None
    cs = [c.strip() for c in CELDA.split(texto)]
    if cs and not cs[0]:
        cs = cs[1:]
    if cs and not cs[-1]:
        cs = cs[:-1]
    return cs or None
