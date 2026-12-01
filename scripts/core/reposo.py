"""RELOJ-SIN-REPOSO: el reloj común que descuenta el reposo de la máquina.

El registro del sistema operativo lo entrega un puerto inyectable en `FUENTE`:
un callable `(desde, hasta)` que devuelve pares `(inicio, fin)` en epoch segundos.
El núcleo no consulta ningún sistema ni conoce su formato: sin fuente, o si la
fuente falla, el resultado es el reloj de pared de siempre. Cada llamador puede
pasar también su propia fuente con el argumento `fuente` (candados y puertos).
"""
from __future__ import annotations

import datetime

FUENTE = None  # el puerto (harness o sistema) la instala; None = reloj de pared


def _epoch(momento):
    """Acepta un `datetime` con zona o un epoch en segundos."""
    if isinstance(momento, datetime.datetime):
        return momento.timestamp()
    return float(momento)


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
    recortados = []
    for par in leidos:
        try:
            ini, fin = _epoch(par[0]), _epoch(par[1])
        except (IndexError, TypeError, ValueError):
            continue
        if fin > ini and fin > a and ini < b:
            recortados.append((max(ini, a), min(fin, b)))
    return recortados


def minutos_despierto(desde, hasta, fuente=None) -> float:
    """Minutos con la máquina despierta entre `desde` y `hasta`."""
    a, b = _epoch(desde), _epoch(hasta)
    reposo = sum(fin - ini for ini, fin in intervalos(a, b, fuente))
    return max(0.0, (b - a - reposo) / 60.0)


def despertar_entre(desde, hasta, fuente=None):
    """Fin del último reposo de la ventana, o None si no hubo despertar."""
    finales = [fin for _ini, fin in intervalos(desde, hasta, fuente)]
    return max(finales) if finales else None


def pasada_muda(estado, hoy, fuente=None, ventana_s=86400) -> bool:
    """Solo la primera pasada tras despertar: calla y marca el hecho en estado.

    La pasada siguiente ya mide con `minutos_despierto` y avisa si corresponde.
    """
    fin = _epoch(hoy)
    despertar = despertar_entre(fin - ventana_s, fin, fuente)
    if despertar is None:
        return False
    visto = estado.setdefault("reposo", {}).get("visto")
    estado["reposo"]["visto"] = despertar
    return visto != despertar
