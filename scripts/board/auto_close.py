#!/usr/bin/env python3
"""Parser puro de filas de STATUS: ya no cierra ni abre archivos (STATUS-UN-RECORRIDO).

`ticket_de_pedido`, `pm_de_pedido`, `TICKET_RE`, `CELDA` y `_celdas` siguen
aquí: `status.py` y `audit.py` los llaman por fila en cada pasada, y un
proceso `relay` por fila es el costo que EN-MAIN-UNA-LECTURA prohíbe
(RUST-70-STATUS los porta con el resto del tablero).
"""
import re

TICKET_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]*$")
CELDA = re.compile(r"(?<!\\)\|")  # la fila puede traer \| escapados


def ticket_de_pedido(pedido_id: str) -> str | None:
    """El ticket es el prefijo del id en la cola de `inbox` antes del primer `--`."""
    ticket = (pedido_id or "").split("--", 1)[0]
    return ticket if TICKET_RE.fullmatch(ticket) else None


def pm_de_pedido(pedido_id: str) -> str | None:
    partes = (pedido_id or "").split("--")
    return partes[1] if len(partes) >= 2 and TICKET_RE.fullmatch(partes[1]) else None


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
