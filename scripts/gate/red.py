"""What is left of the red without the fix in Python (GATE-RED-NATIVE).

The run, its cache and its lock moved to `relay gate red`. Here stay the
reader of an inherited `sin_rojo` (registration) and the overlap check of
full rows (`verde`), until their callers move.
"""
from __future__ import annotations

import os
from datetime import datetime, timedelta


def _puerta():
    """El módulo dw/gate, ya cargado a la hora de correr."""
    from gate import runner as gate
    return gate


# ROJO-POR-CONTRATO: un test que no carga no detecta nada. El veredicto sale
# del JUnit (solo `error`, ningún `failure`) y la regla de carga compara nombres
# de archivo del mensaje con los que el PR agrega, sin mirar el lenguaje.


def _intervalo_gate(fila: dict):
    """[inicio, inicio + duracion_s + espera_s] de una fila, o None si no se puede.

    El código viejo restaba la espera de una corrida que ya la excluía, así que
    `duracion_s` puede ser 0: sumar `espera_s` cubre la corrida y, cuando vale 0,
    es cota superior (falla hacia cerrado). Lo que distingue una fila nueva no
    es su fecha sino el campo `salida_por_hilo`, así que no hay corte de tiempo.
    """
    inicio, dur = fila.get("inicio"), fila.get("duracion_s")
    if not inicio or dur is None:
        return None
    try:
        a = datetime.fromisoformat(inicio)
        return a, a + timedelta(seconds=float(dur) + float(fila.get("espera_s") or 0))
    except (ValueError, TypeError, OverflowError):
        return None


def _cruza_completa_pre_fix(fila: dict) -> bool:
    """¿Fila completa sin `salida_por_hilo` que cruza otra completa?

    Lee gates.jsonl (ruta que la fila conoce); nunca lo reescribe. La propia
    corrida se excluye por sha + inicio. Extraído de gate como el resto de
    este módulo; `GATES` se toma perezoso para no crear ciclo de import.
    """
    if fila.get("salida_por_hilo") or fila.get("modo") != "completa":
        return False
    intervalo = _intervalo_gate(fila)
    if intervalo is None:
        return False
    gestion_dir = fila.get("gestion")
    if not gestion_dir:
        return False
    completas = _completas(os.path.join(gestion_dir, ".sesiones", _puerta().GATES))
    if completas is None:
        return False
    a, b = intervalo
    propia = (fila.get("sha"), fila.get("inicio"))
    return any(clave != propia and a <= fin and ini <= b for clave, ini, fin in completas)


_COMPLETAS: dict = {}


def _completas(ruta: str):
    """Intervalos de las filas completas del libro, leídos una vez por versión.

    GATE-ROJOS-SIN-RELECTURA: `verde()` se llama por fila; releer y parsear el
    libro entero en cada llamada volvía cuadrática la clasificación de rojos
    (horas bajo el candado de base roja). El libro se lee por la `Memoria` común
    de `registros` (sin cambios no abre; un append lee solo lo agregado) y los
    intervalos se recalculan solo si esa versión cambia. None si no se puede leer.
    """
    import core.records as registros
    gestion_dir = os.path.dirname(os.path.dirname(ruta))
    try:
        memo = registros.memoria(gestion_dir, "gates")  # la misma que `_filas_gate`
        todas = memo.filas_jsonl()
        os.stat(ruta)
    except (OSError, ValueError):
        return None
    version = (memo.ino, memo.mtime_ns, memo.offset)
    hit = _COMPLETAS.get(ruta)
    if hit and hit[0] == version:
        return hit[1]
    filas = [f for f in todas if f.get("modo") == "completa"]
    completas = []
    for otra in filas:
        iv = _intervalo_gate(otra)
        if iv:
            completas.append(((otra.get("sha"), otra.get("inicio")), iv[0], iv[1]))
    _COMPLETAS.clear()
    _COMPLETAS[ruta] = (version, completas)
    return completas


def main(argv=None) -> int:
    """El puente de una línea llama a main(argv) al correr como script."""
    return 0
