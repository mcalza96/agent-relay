#!/usr/bin/env python3
"""Partes de `observe.dream` · Efecto de una firma antes/después de un merge.

Código movido sin cambios de comportamiento (ESTRUCTURA-CORTE-DREAM).
"""
from __future__ import annotations

from .state import _leer_filas
import datetime
import subprocess
from core.signatures import _repo_dream, _parse_iso, _consciente


class _EfectoSinComparar(ValueError):
    """Falla de uso de `efecto`: sale 2, no 1 (ver `main`)."""


def _fecha_merge(merge: str) -> datetime.datetime:
    """Fecha del merge: `git log` del SHA en el repo propio, o ISO directo.

    `git log` sale 128 si `<merge>` no es un objeto del repo (fecha o
    SHA inexistente); en ese caso se intenta ISO. Sin `git` disponible
    se cae a ISO igual. Si nada calza, «sin PR vinculado»
    (el vínculo firma→PR lo entrega cada medición, F4 no guarda
    número de PR en el paquete).
    """
    repo = _repo_dream()
    try:
        r = subprocess.run(
            ["git", "log", "-1", "--format=%cI", merge or ""],
            cwd=repo, capture_output=True, text=True, timeout=60)
    except (OSError, subprocess.SubprocessError):
        r = None
    if r is not None and r.returncode == 0:
        fecha = _parse_iso(r.stdout.strip())
        if fecha is not None:
            return fecha
    directa = _parse_iso(merge)
    if directa is not None:
        return directa
    raise _EfectoSinComparar(
        f"sin PR vinculado: merge '{merge}' no existe en el repo")


def efecto(gestion: str, firma_spec: str, merge: str) -> tuple[str, bool]:
    """Frecuencia por 100 sesiones de la firma antes/después del merge.

    Ventanas por `inicio`: `< merge` vs `>= merge`. Filas sin `inicio`
    ISO válido no se ubican en ventana y se ignoran. Frecuencia por
    lado = `100 * sesiones_que_tocan_la_firma / sesiones_en_ventana`.
    `f_after < f_before` (estricto) → «efecto real» (True); si no, la
    firma «vuelve al paquete» (False). No muta nada.
    """
    partes = firma_spec.split("|", 1) if isinstance(firma_spec, str) else []
    if len(partes) != 2 or not partes[0].strip() or not partes[1].strip():
        raise _EfectoSinComparar(
            f"firma malformada ({firma_spec!r}): "
            "se espera '<clase>|<clave>'")
    clase, clave = partes[0].strip(), partes[1].strip()
    fecha = _consciente(_fecha_merge(merge))
    filas = _leer_filas(gestion)
    antes_total = antes_tocan = despues_total = despues_tocan = 0
    for fila in filas:
        inicio = _parse_iso(fila.get("inicio")) if isinstance(fila, dict) else None
        if inicio is None:
            continue
        firmas = fila.get("firmas") or []
        toca = (isinstance(firmas, list) and any(
            isinstance(f, dict) and str(f.get("clase")) == clase
            and str(f.get("clave")) == clave for f in firmas))
        if _consciente(inicio) < fecha:
            antes_total += 1
            antes_tocan += toca
        else:
            despues_total += 1
            despues_tocan += toca
    if antes_total == 0 or despues_total == 0:
        lado = "antes" if antes_total == 0 else "después"
        raise _EfectoSinComparar(
            f"sin con qué comparar: ventana de {lado} con 0 sesiones "
            f"(merge {fecha.isoformat()})")
    f_before = 100 * antes_tocan / antes_total
    f_after = 100 * despues_tocan / despues_total
    real = f_after < f_before
    veredicto = ("efecto real" if real
                 else "la firma vuelve al paquete")
    salida = (f"firma: {clase} | {clave}\n"
              f"merge: {fecha.isoformat()}\n"
              f"antes: {antes_total} sesiones, {antes_tocan} tocan, "
              f"frecuencia={f_before:.1f} por 100 sesiones\n"
              f"después: {despues_total} sesiones, {despues_tocan} tocan, "
              f"frecuencia={f_after:.1f} por 100 sesiones\n"
              f"veredicto: {veredicto}\n")
    return salida, real
