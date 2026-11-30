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
from core.records import (congelado as _congelado,  # CORTE-CAPAS-BOARD: capa 0, identidad única
                          congelamientos as _congelamientos)

_CONGELA_RE = re.compile(r"(?im)^congela\s*:\s*(.+?)\s*$")
_CONGELA_PARA_RE = re.compile(r"(?im)^congela-para\s*:\s*(.+?)\s*$")
_CONGELA_DUENO_RE = re.compile(r"(?im)^congela-due[ñn]o\s*:\s*(.+?)\s*$")
_ESTADO_RE = re.compile(r"(?im)^estado\s*:\s*(.+?)\s*$")


# `_congelamientos` y `_congelado` viven en core.records (CORTE-CAPAS-BOARD):
# una sola definición, reexportada aquí con el mismo nombre para los parcheos.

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
