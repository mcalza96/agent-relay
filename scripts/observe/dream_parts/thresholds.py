#!/usr/bin/env python3
"""Partes de `observe.dream` · Propuesta de umbrales p90 (solo propone, nunca aplica).

Código movido sin cambios de comportamiento (ESTRUCTURA-CORTE-DREAM).
"""
from __future__ import annotations

from .state import DIR, DREAM, GATES, METRICAS, PROPUESTOS, _escribir_json
import datetime
import os
import subprocess
import core.thresholds as umbrales_mod
from observe.pulse import _corridas_gate, _rojo_sin_fix_estado
from core.signatures import _parse_iso, _consciente, _filas_jsonl, _p90


# DREAM-UMBRALES §1 (dueño, M-189): p90 de duración de tickets sanos y gates
# sanos por proyecto; SOLO PROPONE (escribe umbrales-propuestos.json + stdout,
# nunca el archivo de umbrales: lo aplica el dueño editándolo).
UMBRAL_MIN_N = 20
VENTANA_DIAS = 30
# Claves del valor vigente en <gestion>/umbrales.json (ver `actual_s`):
# viven en POR_DEFECTO con 0 = sin umbral y se leen SOLO vía
# `umbrales.leer(gestion)` (chokepoint único, UMBRALES-DREAM).
TICKET_ACTUAL = "ticket_p90_s"
GATE_ACTUAL = "gate_p90_s"


def _repo_de(gestion: str) -> str | None:
    """Repo git que contiene a la gestión (por `.git`), o None si no hay."""
    d = os.path.abspath(gestion)
    while True:
        if os.path.exists(os.path.join(d, ".git")):
            return d
        padre = os.path.dirname(d)
        if padre == d:
            return None
        d = padre


def _cambio_umbrales(gestion: str) -> datetime.datetime | None:
    """Cuándo se aplicó por última vez el archivo de umbrales del proyecto.

    Último commit que tocó `<gestion>/umbrales.json`; sin git, su mtime; sin
    archivo, None (la ventana cae al máximo de 30 días).
    """
    path = os.path.join(gestion, umbrales_mod.ARCHIVO)
    repo = _repo_de(gestion)
    if repo is not None and os.path.isfile(path):
        try:
            r = subprocess.run(
                ["git", "log", "-1", "--format=%cI", "--",
                 os.path.relpath(path, repo)],
                cwd=repo, capture_output=True, text=True, timeout=60)
        except (OSError, subprocess.SubprocessError):
            r = None
        if r is not None and r.returncode == 0 and r.stdout.strip():
            fecha = _parse_iso(r.stdout.strip())
            if fecha is not None:
                return fecha
    try:
        return datetime.datetime.fromtimestamp(
            os.path.getmtime(path), tz=datetime.timezone.utc)
    except OSError:
        return None


def _ventana(gestion: str, ahora: datetime.datetime) -> tuple:
    """(desde, hasta): desde el último cambio de umbrales, máx 30 días."""
    minima = ahora - datetime.timedelta(days=VENTANA_DIAS)
    cambio = _cambio_umbrales(gestion)
    desde = _consciente(cambio) if cambio is not None else minima
    if desde < minima:
        desde = minima
    if desde > ahora:
        desde = ahora
    return desde, ahora


def _duracion(fila: dict):
    """duracion_s numérica o None (sin inventar números)."""
    d = fila.get("duracion_s")
    if isinstance(d, bool) or not isinstance(d, (int, float)):
        return None
    return d


def _en_ventana(fila: dict, desde, hasta) -> bool:
    inicio = _parse_iso(fila.get("inicio"))
    return inicio is not None and desde <= _consciente(inicio) <= hasta


def _sanos_ticket(filas: list[dict], desde, hasta) -> list:
    """Duraciones de tickets sanos: sesión dev cuyo ticket tuvo exactamente
    una sesión dev en todo el archivo (sin relanzamiento ni returned)."""
    por_ticket: dict = {}
    for fila in filas:
        if not isinstance(fila, dict) or fila.get("rol") != "dev":
            continue
        ticket = fila.get("ticket")
        if not ticket:
            continue
        por_ticket.setdefault(ticket, []).append(fila)
    durs = []
    for rs in por_ticket.values():
        if len(rs) != 1:
            continue
        fila = rs[0]
        if not _en_ventana(fila, desde, hasta):
            continue
        d = _duracion(fila)
        if d is not None:
            durs.append(d)
    return durs


def _sanos_gate(filas: list[dict], desde, hasta) -> list:
    """Duraciones de gates sanos: corridas (`_corridas_gate`) con ok."""
    durs = []
    for fila in _corridas_gate(filas):
        if not isinstance(fila, dict) or fila.get("resultado") != "ok":
            continue
        if not _en_ventana(fila, desde, hasta):
            continue
        d = _duracion(fila)
        if d is not None:
            durs.append(d)
    return durs


def _vigente(gestion: str, clave: str):
    """Valor vigente vía el chokepoint `umbrales.leer`, o None si no hay.

    `0` = sin umbral (POR_DEFECTO): sin umbral vigente no hay propuesta,
    y `0` nunca se compara como umbral (`duracion_s > 0` sería «todo es
    atípico»). Un archivo inválido cae a los defaults vía `leer` (avisa
    con `[bloqueo]` por stderr), igual que el resto de los lectores.
    """
    valor = umbrales_mod.leer(gestion).get(clave)
    if isinstance(valor, bool) or not isinstance(valor, (int, float)):
        return None
    return valor or None


def _propuesta(durs: list, globales: list, actual) -> dict:
    """n >= 20 en la ventana → p90 del proyecto; si no, p90 global; global
    con n < 20 → sin propuesta (p90 null), se informa n."""
    if len(durs) >= UMBRAL_MIN_N:
        return {"p90_s": _p90(durs), "n": len(durs), "fuente": "proyecto",
                "actual_s": actual}
    if len(globales) >= UMBRAL_MIN_N:
        return {"p90_s": _p90(globales), "n": len(globales),
                "fuente": "global", "actual_s": actual}
    return {"p90_s": None, "n": len(globales), "fuente": "global",
            "actual_s": actual}


def _linea(gestion: str, metrica: str, prop: dict) -> str:
    actual = "sin umbral" if prop["actual_s"] is None else f"{prop['actual_s']} s"
    if prop["p90_s"] is None:
        return (f"{gestion}: {metrica}: sin propuesta "
                f"(n={prop['n']} en {prop['fuente']} < {UMBRAL_MIN_N})")
    return (f"{gestion}: {metrica}: actual {actual} → "
            f"propuesto {prop['p90_s']} s "
            f"({prop['fuente']}, n={prop['n']})")


def umbrales(gestiones: list[str]) -> str:
    """Propone el p90 de tickets y gates sanos por proyecto (solo propone).

    Escribe `<gestion>/.sesiones/dream/umbrales-propuestos.json` por gestión y
    devuelve una línea legible por métrica (actual → propuesto, fuente y n).
    Nunca escribe el archivo de umbrales.
    """
    if not gestiones:
        raise ValueError("umbrales necesita al menos una gestión")
    ahora = datetime.datetime.now().astimezone()
    lotes = []
    for gestion in gestiones:
        metricas = _filas_jsonl(gestion, METRICAS)
        gates = _filas_jsonl(gestion, GATES)
        desde, hasta = _ventana(gestion, ahora)
        lotes.append({"gestion": gestion, "desde": desde, "hasta": hasta,
                      "ticket": _sanos_ticket(metricas, desde, hasta),
                      "gate": _sanos_gate(gates, desde, hasta)})
    glob_ticket = [d for lote in lotes for d in lote["ticket"]]
    glob_gate = [d for lote in lotes for d in lote["gate"]]
    lineas = []
    for lote in lotes:
        gestion = lote["gestion"]
        prop_ticket = _propuesta(lote["ticket"], glob_ticket,
                                 _vigente(gestion, TICKET_ACTUAL))
        prop_gate = _propuesta(lote["gate"], glob_gate,
                               _vigente(gestion, GATE_ACTUAL))
        _escribir_json(os.path.join(gestion, DIR, DREAM, PROPUESTOS), {
            "fecha": ahora.isoformat(timespec="seconds"),
            "ventana": {"desde": lote["desde"].isoformat(timespec="seconds"),
                        "hasta": lote["hasta"].isoformat(timespec="seconds")},
            "ticket": prop_ticket, "gate": prop_gate})
        lineas.append(_linea(gestion, "ticket", prop_ticket))
        lineas.append(_linea(gestion, "gate", prop_gate))
    return "\n".join(lineas) + "\n"
