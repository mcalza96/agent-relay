#!/usr/bin/env python3
"""Fases de un comando de gate (PERF-29 M-634: extraídas de `cierre.py`)."""
from __future__ import annotations

import time


def fases_comando(comando: str) -> list[str] | None:
    """Fases por && de nivel superior; None si otro operador o sin cerrar."""
    f, a, q, p = [], [], "", 0
    for i, c in enumerate(comando):
        if q:
            if c == q: q = ""
        elif c in "'\"": q = c
        elif c == "(": p += 1
        elif c == ")":
            p -= 1
            if p < 0: return None
        elif comando[i:i+2] == "&&" and not p:
            f.append("".join(a).strip()); a = []; continue
        elif c == "&" and comando[i-1:i+1] == "&&": continue
        elif c in ";&|\n": return None
        a.append(c)
    if q or p: return None
    f.append("".join(a).strip())
    return None if any(not x for x in f) else f


def correr_fases(comando: str, correr, fases: dict) -> tuple:
    pasos = fases_comando(comando)
    if pasos is None: return None
    codigo, salida = 0, ""
    for paso in pasos:
        t0 = time.perf_counter()
        codigo, parcial = correr(paso)
        fases[paso if len(paso) <= 80 else paso[:77] + "..."] = round(time.perf_counter() - t0, 2)
        salida += parcial
        if codigo: break
    return codigo, salida
