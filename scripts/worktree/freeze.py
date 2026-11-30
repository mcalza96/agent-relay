#!/usr/bin/env python3
"""Congelamientos declarados en decisiones/: `congela:` lo cumple el código.

Una decisión con estado vigente o temporal puede declarar
`congela: <rutas o globs>` (y `congela-para:` / `congela-dueño:` con los
exentos). El lanzador de `inbox` rechaza el pedido y `dw.registro.register_pr`
rechaza la PR cuando tocan una ruta congelada, citando la decisión.

Este módulo no importa `inbox`: la dependencia va hacia acá (stdlib y el lector
único de la config), para no crear ciclos.
"""
from __future__ import annotations

import fnmatch
import glob
import os
import re

from core import receipt_contract
from core import puertos  # CORTE-CAPAS-MAILBOX: se inscribe como proveedor del puerto

puertos.registrar("descongelar", __name__, "exigir_descongelado")

_CONGELA_RE = re.compile(r"(?im)^congela\s*:\s*(.+?)\s*$")
_CONGELA_PARA_RE = re.compile(r"(?im)^congela-para\s*:\s*(.+?)\s*$")
_CONGELA_DUENO_RE = re.compile(r"(?im)^congela-due[ñn]o\s*:\s*(.+?)\s*$")
_ESTADO_RE = re.compile(r"(?im)^estado\s*:\s*(.+?)\s*$")


def _congelamientos(gestion_dir: str) -> list[tuple[str, list[str], set[str]]]:
    """[(decisión, globs, exentos)] con congelamiento vigente.

    Una decisión en `decisiones/` declara `congela: <rutas o globs>`
    (separados por comas o espacios) y `congela-para: <TICKET>` (el que lo
    libera, exento junto al dueño si declara `congela-dueño:`). Solo vale con
    estado vigente o temporal: caducada, parcial o reemplazada no congela.
    """
    out = []
    try:
        rutas = sorted(glob.glob(os.path.join(gestion_dir, "decisiones", "*.md")))
    except Exception:
        return []
    for ruta in rutas:
        try:
            with open(ruta, encoding="utf-8") as f:
                texto = f.read()
        except OSError:
            continue
        m = _ESTADO_RE.search(texto)
        estado = (m.group(1).strip().lower() if m else "")
        if not (estado.startswith("vigente") or estado.startswith("temporal")):
            continue
        mc = _CONGELA_RE.search(texto)
        if not mc:
            continue
        globs = [g for g in re.split(r"[,\s]+", mc.group(1).strip()) if g]
        if not globs:
            continue
        exentos = set()
        for rx in (_CONGELA_PARA_RE, _CONGELA_DUENO_RE):
            me = rx.search(texto)
            if me:
                exentos.update(t for t in re.split(r"[,\s]+", me.group(1).strip()) if t)
        out.append((os.path.basename(ruta), globs, exentos))
    return out


def _congelado(gestion_dir: str, archivos: set[str] | list[str], ticket: str) -> str | None:
    """El congelamiento que `ticket` rompería al tocar `archivos`, o None.

    Cita la decisión y el glob: el rechazo de `lanzar` y `registrar-pr` la
    incluye tal cual. Exentos: el dueño y el que libera (`congela-para`).
    """
    if not archivos or not ticket:
        return None
    for decision, globs, exentos in _congelamientos(gestion_dir):
        if ticket in exentos:
            continue
        for patron in globs:
            for a in sorted(archivos):
                if fnmatch.fnmatchcase(a, patron) or fnmatch.fnmatchcase(a.lstrip("./"), patron):
                    return (f"la decisión {decision} congela `{patron}` "
                            f"y {ticket} toca `{a}`")
    return None


def exigir_descongelado(root: str, project: str, ticket: str,
                        archivos_ticket, gestion_mod=None) -> None:
    """Lanza ValueError si `ticket` toca una ruta congelada (punto 2 CONGELA).

    Llamada fina para el lanzador de `inbox`, dentro del candado: resuelve la gestión,
    lee los `## Files` del ticket con `archivos_ticket(gestion, ticket)` y
    rechaza citando la decisión. `gestion_mod` es el módulo `gestion` o None.
    """
    gdir = None
    if gestion_mod is not None:
        try:
            gdir = gestion_mod.raiz_gestion(project)
        except Exception:
            gdir = None
    if not gdir:
        gdir = os.path.dirname(os.path.abspath(root))
    # REGISTROS-POR-LINEA: al lanzar, las rutas declaradas como registros por
    # línea no congelan (sí siguen congelando al registrar la PR).
    ignorar = receipt_contract.registros_por_linea(project)
    archivos = {a for a in archivos_ticket(gdir, ticket)[1]
                if receipt_contract.ruta_normal(a) not in ignorar}
    rechazo = _congelado(gdir, archivos, ticket)
    if rechazo is not None:
        raise ValueError(f"lanzar no encola {ticket}: {rechazo}")
