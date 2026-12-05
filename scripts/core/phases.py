"""Fases de un comando de gate (PERF-29 M-634: extraídas del módulo de cierre).

GATE-FAIL-FAST: un `gate` de texto es una sola fase; uno declarado como lista es
una fase por elemento, cronometrada y con corte en el primer rojo, que se nombra.
"""
from __future__ import annotations

import time


def comandos(comando) -> list:
    """Fases del gate: una lista es una por elemento; texto es una sola fase."""
    if isinstance(comando, (list, tuple)):
        return list(comando)
    return [comando]


def correr_fases(comando, correr, fases: dict | None) -> tuple:
    """Corre cada fase en orden; para en el primer rojo. → (codigo, salida)."""
    codigo, salida = 0, ""
    for paso in comandos(comando):
        t0 = time.perf_counter()
        codigo, parcial = correr(paso)
        if fases is not None:
            fases[paso if len(paso) <= 80 else paso[:77] + "..."] = round(time.perf_counter() - t0, 2)
        salida += parcial
        if codigo:  # GATE-FASE-ROJA: el aviso nombra la fase que cortó
            salida += f"\n[fase-roja] {paso[:120]}\n"
            break
    return codigo, salida
