#!/usr/bin/env python3
"""COLA-TICKETS: la evaluación de `lanzables` como vista de la tabla de proyectos.

Un solo punto para normalizar la evaluación que ya hace el lanzador: la celda
`L/E`, las sublíneas del proyecto abierto y el estado ciego. `pulso` la llama
una vez por pasada y `panel` solo pinta, sin reglas propias de lanzabilidad.
"""
from __future__ import annotations

import datetime
import glob
import os


def _filas_tickets(filas: list[dict]) -> list[str]:
    """Sublíneas para el proyecto abierto: primero listos, luego espera."""
    salida = []
    for f in filas:
        motivo, dias = f.get("motivo"), f.get("dias")
        salida.append(
            "    " + f"{'listo' if motivo is None else 'espera':<6} "
            f"{str(f.get('ticket') or ''):<22} {str(f.get('pm') or '—'):<16} "
            f"{str(motivo or '—'):<40} {dias if dias is not None else '—'} d")
    return salida


def normalizar(datos) -> dict:
    """Normaliza la evaluación (lista de `lanzables` o ya vista) para la tabla."""
    if not datos:
        return {"celda": "", "filas": [], "listos": 0, "esperando": 0, "ciego": False}
    if isinstance(datos, dict):
        if datos.get("ciego"):
            return {"celda": "CIEGO:tickets", "filas": [],
                    "listos": 0, "esperando": 0, "ciego": True}
        if "celda" in datos:
            return datos
        filas = datos.get("tickets") or datos.get("detalle") or []
        listos = datos.get("listos", sum(1 for f in filas if f.get("motivo") is None))
        espera = datos.get("esperando", len(filas) - listos)
        return {"celda": f"{listos}/{espera}", "filas": _filas_tickets(filas),
                "listos": listos, "esperando": espera, "ciego": False}
    filas = sorted(datos, key=lambda f: (f.get("motivo") is not None,
                                         -(f.get("dias") or 0), str(f.get("ticket"))))
    listos = sum(1 for f in filas if f.get("motivo") is None)
    return {"celda": f"{listos}/{len(filas) - listos}", "filas": _filas_tickets(filas),
            "listos": listos, "esperando": len(filas) - listos, "ciego": False}


def vista(gestion: str, ahora) -> dict:
    """Motivos del lanzador y espera desde el STATUS; ilegible dice `CIEGO`."""
    import lanzables
    from inbox import _filas_status
    ciego = any(not os.access(p, os.R_OK) for p in
                glob.glob(os.path.join(gestion, "epic-*", "STATUS.md")))
    try:
        filas = lanzables.lanzables(gestion)   # la evalúa el lanzador
    except (OSError, ValueError, RuntimeError):
        filas, ciego = [], True
    altas = {}
    if not ciego:
        try:
            from dw import estado as motor  # perezoso: el memo vive en el motor
            memo = motor._AMBITO.get()
            if memo is None or not motor._igual_ruta(getattr(memo, "gestion", ""), gestion):
                memo = None
            filas2 = memo.filas_status(gestion) if memo is not None else _filas_status(gestion)
            altas = {t: (c[6] if len(c) > 6 else "")
                     for _e, t, c in filas2}
        except (OSError, ValueError):
            ciego = True
    if ciego:
        return normalizar({"ciego": True})
    hoy = ahora.date() if isinstance(ahora, datetime.datetime) else ahora
    for f in filas:
        token = str(altas.get(f.get("ticket")) or "").split()
        try:
            edad = (hoy - datetime.date.fromisoformat(token[0])).days
        except (ValueError, IndexError):
            edad = None
        f["dias"] = max(0, edad) if edad is not None else None
    return normalizar(filas)
