#!/usr/bin/env python3
"""Líneas con pedido vivo y clave estable de los avisos del barrido.

RELOJ-SIN-REPOSO R7: saqué de `sweep.py` la detección de línea viva y la clave
estable del dedup, para que la fachada quede bajo el tope de 1000 líneas con
margen. Misma conducta: los mismos lectores y el mismo fail-closed.
"""
from __future__ import annotations

import inbox
from core.records import VIVOS, launch_records, recibos


def linea_con_pedido_vivo(root: str, name: str) -> bool:
    """Línea con dev vivo o recibo en `lanzado`/`en_gate`: no es descartable."""
    por_id = {e.get("id"): e.get("linea") for e in launch_records(root)}
    for pid, datos, _ruta in recibos(root):
        if datos.get("status") in VIVOS and (datos.get("linea") or por_id.get(pid)) == name:
            return True
    try:
        corriendo = {t for ts in inbox.devs_corriendo(root).values() for t in ts}
    except Exception:
        return False
    return any(e.get("linea") == name and e.get("ticket") in corriendo
               for e in launch_records(root))


def clave_resto(resto: str) -> str:
    """Identidad estable del resto: el texto varía, la clave no."""
    partes = resto.split()
    if resto.startswith("rama huerfana"):
        return "rama:" + (partes[2] if len(partes) > 2 else resto)
    return "linea:" + (partes[1] if resto.startswith("linea ") else resto)
