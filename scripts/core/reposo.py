"""Sleep-discounted clock (RUST-50 bridge): decisions in `relay motor`.

The operating-system source stays an injectable callable in `FUENTE`.
Only the window clipping moved to the motor; every caller keeps its shape.
"""
from __future__ import annotations

import datetime

from core import rust_puente as _puente

FUENTE = None  # el puerto (harness o sistema) la instala; None = reloj de pared


def _epoch(momento):
    """Acepta un `datetime` con zona o un epoch en segundos."""
    if isinstance(momento, datetime.datetime):
        return momento.timestamp()
    return float(momento)


def _pares_carga(leidos):
    """Validates source pairs locally; the motor only clips clean numbers."""
    limpios = []
    for par in leidos or ():
        try:
            ini, fin = _epoch(par[0]), _epoch(par[1])
        except (IndexError, TypeError, ValueError):
            continue
        limpios.append([ini, fin])
    return limpios


def intervalos(desde, hasta, fuente=None):
    """Reposo recortado a la ventana; `[]` sin fuente, sin datos o con error."""
    proveedor = fuente if fuente is not None else FUENTE
    if proveedor is None:
        return []
    a, b = _epoch(desde), _epoch(hasta)
    try:
        leidos = proveedor(a, b) or ()
    except Exception:
        return []
    return [tuple(par) for par in _puente.llamar(
        "motor", {"op": "reloj.intervalos", "desde": a, "hasta": b,
                  "pares": _pares_carga(leidos)})["pares"]]


def minutos_despierto(desde, hasta, fuente=None) -> float:
    """Minutos con la máquina despierta entre `desde` y `hasta`."""
    proveedor = fuente if fuente is not None else FUENTE
    a, b = _epoch(desde), _epoch(hasta)
    try:
        leidos = proveedor(a, b) or () if proveedor is not None else ()
    except Exception:
        return max(0.0, (b - a) / 60.0)
    return float(_puente.llamar(
        "motor", {"op": "reloj.minutos", "desde": a, "hasta": b,
                  "pares": _pares_carga(leidos)})["minutos"])
