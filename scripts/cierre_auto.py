#!/usr/bin/env python3
"""Parseo compartido de STATUS. Ya no cierra filas: el estado se deriva en status.py.

`status.estado_derivado` es el único punto que decide `pending`/`in progress`/
`reported`/`closed` desde los recibos y main. Los lectores pasan por
`inbox._filas_status`, que usa ese punto.
"""
from __future__ import annotations

import glob
import os
import re
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import inbox  # noqa: E402

TICKET_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]*$")
CELDA = re.compile(r"(?<!\\)\|")  # la fila puede traer \| escapados


def ticket_de_pedido(pedido_id: str) -> str | None:
    """El ticket es el prefijo del id antes del primer `--` (`inbox.lanzar`)."""
    ticket = (pedido_id or "").split("--", 1)[0]
    return ticket if TICKET_RE.fullmatch(ticket) else None


def pm_de_pedido(pedido_id: str) -> str | None:
    """El PM dueño es el segundo tramo del id (`<ticket>--<pm>--…`)."""
    partes = (pedido_id or "").split("--")
    if len(partes) >= 2 and inbox.NAME.match(partes[1]):
        return partes[1]
    return None


def _celdas(linea: str) -> list[str] | None:
    texto = linea.strip()
    if not texto.startswith("|"):
        return None
    partes = [c.strip() for c in CELDA.split(texto)]
    if partes and partes[0] == "":
        partes = partes[1:]
    if partes and partes[-1] == "":
        partes = partes[:-1]
    return partes


def _filas(gr: str, ticket: str) -> list[tuple[str, int, list[str]]]:
    """Filas `| <ticket> …` en los STATUS activos (`epic-*/STATUS.md`)."""
    halladas: list[tuple[str, int, list[str]]] = []
    for ruta in sorted(glob.glob(os.path.join(gr, "epic-*", "STATUS.md"))):
        try:
            with open(ruta, encoding="utf-8") as f:
                texto = f.read()
        except OSError:
            continue
        for i, linea in enumerate(texto.split("\n")):
            celdas = _celdas(linea)
            if not celdas or len(celdas) < 4:
                continue
            primera = celdas[0]
            if primera == ticket or primera.startswith(ticket + " "):
                halladas.append((ruta, i, celdas))
    return halladas
