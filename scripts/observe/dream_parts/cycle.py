#!/usr/bin/env python3
"""Partes de `observe.dream` · Ciclo lanzar → main por ticket (solo lee, no muta).

Código movido sin cambios de comportamiento (ESTRUCTURA-CORTE-DREAM).
"""
from __future__ import annotations

from .state import _leer_filas
from .thresholds import _duracion
import datetime
import os
import statistics
import subprocess
from worktree.state import recibos as leer_recibos
from core.signatures import _parse_iso, _consciente, _p90


# DREAM-CICLO (dueño vía claude M-673, PO M-245): lanzar → main por ticket
# con 4 tramos, solo datos existentes (lanzar, métricas, recibos):
# - dev: duracion_s de la primera sesión dev (metricas.jsonl).
# - espera: suma de (ts del relanzamiento − fin de la última sesión dev
#   previa); 0 sin relanzamientos. Las rondas intermedias son espera de
#   revisión del PM.
# - rework: suma de duracion_s desde la 2ª sesión dev; 0 con una sola.
# - merge: hora del commit verificado en main (`git log` en el proyecto
#   del recibo; cae al mtime del recibo cerrado si no está disponible)
#   − fin de la última sesión dev (revisión final + PR + preview +
#   mergear; el recibo no trae timestamps y su mtime cambia con
#   copia/retoque, así que el `git log` manda cuando se puede).
# total: hora del merge − primer lanzar. Sin lanzar con ts, sin sesión
# dev válida (inicio + duracion_s) o sin recibo cerrado: fila sin dato,
# no se inventa nada. Recibos huérfanos (id sin entrada en lanzar/log)
# se ignoran: el ticket no se adivina del formato del id.



def _ciclo_recibos(gestion: str) -> dict:
    """(mtime, status, sha-verificada, proyecto) por id de lanzamiento.

    `verified` es el HEAD de main al cerrar (el commit del merge) y
    `project` su repo: con ambos la hora del merge sale de `git log`
    (el mtime cambia con copia/retoque del recibo). Sin alguno de los
    dos se usa el mtime. Rotos se saltan."""
    out: dict = {}
    for rid, datos, path in leer_recibos(os.path.join(gestion, "inbox")):
        try:
            mtime = int(path.stat().st_mtime)
        except OSError:
            continue
        sha = datos.get("verified")
        if not (isinstance(sha, str) and len(sha) == 40
                and all(c in "0123456789abcdef" for c in sha)):
            sha = None
        proyecto = datos.get("project")
        if not isinstance(proyecto, str) or not proyecto:
            proyecto = None
        out[rid] = (mtime, datos.get("status"), sha, proyecto)
    return out


def _ciclo_hora_merge(proyecto: str | None, sha: str | None,
                      mtime: int) -> int:
    """Hora del merge en main, o el mtime del recibo si no se puede.

    `git log` local del commit verificado (sin red); cualquier falla
    (sin proyecto, sin sha, git ausente, sha desconocido) cae al mtime.
    """
    if proyecto is not None and sha is not None:
        try:
            r = subprocess.run(
                ["git", "-C", proyecto, "log", "-1", "--format=%ct", sha],
                capture_output=True, text=True, timeout=60)
        except (OSError, subprocess.SubprocessError):
            r = None
        if r is not None and r.returncode == 0:
            try:
                return int(r.stdout.strip())
            except ValueError:
                pass
    return mtime


def _ciclo_sesiones(filas: list[dict], ticket: str) -> list:
    """Sesiones dev válidas del ticket: inicio parseable + duracion_s
    numérica, ordenadas por (inicio, fila)."""
    out = []
    for i, fila in enumerate(filas):
        if not isinstance(fila, dict) or fila.get("rol") != "dev":
            continue
        if fila.get("ticket") != ticket:
            continue
        ini = _parse_iso(fila.get("inicio"))
        dur = _duracion(fila)
        if ini is None or dur is None:
            continue
        out.append((_consciente(ini), dur, i))
    out.sort(key=lambda s: (s[0], s[2]))
    return [(ini, dur) for ini, dur, _ in out]


def _ciclo_num(valor):
    """Entero si es integral (la mediana de n par puede dar .5)."""
    if isinstance(valor, float) and valor.is_integer():
        return int(valor)
    return valor


def _ciclo_stat(vals: list):
    """(mediana, p90) o (None, None) sin valores."""
    if not vals:
        return None, None
    return (_ciclo_num(statistics.median(vals)),
            _ciclo_num(_p90(vals)))


def ciclo(gestion: str) -> str:
    """Lanzar → main por ticket con 4 tramos + tabla. Solo lee, no muta."""
    # El lector canónico queda en `observe.dream` (candado de ruta).
    from observe.dream import _ciclo_lanzamientos
    filas = _leer_filas(gestion)
    lanzar = _ciclo_lanzamientos(gestion)
    recibos = _ciclo_recibos(gestion)
    por_id = {}
    for ticket, ls in lanzar.items():
        for _, rid in ls:
            if rid is not None:
                por_id[rid] = ticket
    tickets = sorted(set(lanzar)
                     | {f.get("ticket") for f in filas
                        if isinstance(f, dict) and f.get("rol") == "dev"
                        and f.get("ticket")})
    devs, esperas, reworks, merges = [], [], [], []
    tabla = []
    for ticket in tickets:
        ls = sorted(ts for ts, _ in lanzar.get(ticket, [])
                    if ts is not None)
        sesiones = _ciclo_sesiones(filas, ticket)
        mtimes = sorted(_ciclo_hora_merge(proyecto, sha, m)
                        for rid, (m, st, sha, proyecto)
                        in recibos.items()
                        if por_id.get(rid) == ticket and st == "closed")
        relanz = max(0, len(lanzar.get(ticket, [])) - 1)
        dev = espera = rework = merge = total = None
        if ls and sesiones and mtimes:
            durs = [d for _, d in sesiones]
            fines = [ini + datetime.timedelta(seconds=d)
                     for ini, d in sesiones]
            t_merge = max(mtimes)
            dev = _ciclo_num(durs[0])
            rework = _ciclo_num(sum(durs[1:]))
            gaps = []
            atribuible = True
            for L in ls[1:]:
                previas = [f for (ini, _), f in zip(sesiones, fines)
                            if ini < L]
                if not previas:
                    atribuible = False
                    break
                # Desde el fin real: un relanzamiento anterior al fin
                # (solape o skew entre relojes) esperó 0, nunca negativo.
                gaps.append(max(0, int((L - max(previas)).total_seconds())))
            if atribuible:
                espera = sum(gaps)
            merge = t_merge - int(max(fines).timestamp())
            total = t_merge - int(ls[0].timestamp())
        for tramo, vals in ((dev, devs), (espera, esperas),
                            (rework, reworks), (merge, merges)):
            if tramo is not None:
                vals.append(tramo)
        def celda(v):
            return "sin dato" if v is None else str(v)
        tabla.append(f"{ticket} | {celda(dev)} | {celda(espera)} | "
                     f"{celda(rework)} | {celda(merge)} | {celda(total)} | "
                     f"{relanz}")
    lineas = [f"ciclo: {gestion} ({len(tickets)} tickets)"]
    for nombre, vals in (("dev", devs), ("espera", esperas),
                         ("rework", reworks), ("merge", merges)):
        med, p90 = _ciclo_stat(vals)
        if med is None:
            lineas.append(f"{nombre}: sin dato")
        else:
            lineas.append(f"{nombre}: mediana {med} s, p90 {p90} s")
    lineas.append("ticket | dev_s | espera_s | rework_s | merge_s | "
                  "total_s | relanz")
    lineas.extend(tabla)
    return "\n".join(lineas) + "\n"
