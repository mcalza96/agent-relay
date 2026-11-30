#!/usr/bin/env python3
"""Partes de `observe.dream` · Despacho por tabla: `USO`, `DESPACHO` y `main` del dream.

Código movido sin cambios de comportamiento (ESTRUCTURA-CORTE-DREAM).
"""
from __future__ import annotations

from .cycle import ciclo
from .effect import _EfectoSinComparar, efecto
from .pmpo import pmpo
from .recalc import recalcular
from .state import estado, preparar
from .thresholds import umbrales
from core import paths as _paths
import subprocess
import sys
import observa as observa_mod


# DREAM-DISPATCH (M-295, post-125): despacho por tabla. Agregar un comando
# es una línea en DESPACHO (más su argspec en _USO_ARGS, vigilado por el
# candado tabla-USO en test_dream.py): `main` y `USO` salen de acá, no de
# ramas `elif` ni de un literal aparte.


def _uso() -> int:
    """Escribe el USO generado desde la tabla y sale 2."""
    sys.stderr.write(USO.format(prog=_paths.ruta_vieja("dream").name))
    return 2


def _cli_una_gestion(función):
    """Adaptador `cmd <gestion>` con salida de texto: escribe, sale 0."""
    def corre(args):
        if len(args) != 1:
            return _uso()
        sys.stdout.write(función(args[0]))
        return 0
    return corre


def _cli_umbrales(args):
    sys.stdout.write(umbrales(args))
    return 0


def _cli_efecto(args):
    if len(args) != 3:
        return _uso()
    salida, real = efecto(*args)
    sys.stdout.write(salida)
    return 0 if real else 1


def _cli_observa(args):
    """`observa <gestion>`, `observa devs <gestion> [--desde F]` o `observa escapes <gestion>`."""
    if args[:1] in (["devs"], ["escapes"]):
        modo, args = args[0], args[1:]; gestion, desde, i = None, None, 0
        while i < len(args):
            if modo == "devs" and args[i] == "--desde" and i + 1 < len(args):
                desde = args[i + 1]; i += 2
            elif gestion is None and not args[i].startswith("-"):
                gestion = args[i]; i += 1
            else:
                return _uso()
        if gestion is None: return _uso()
        try:
            if modo == "escapes":
                fijos = observa_mod.observa_escapes(observa_mod._repo_dream())
                sin = sorted(f["sha"][:12] for f in fijos if f["pr"] == "sin atribuir"); con = sum(1 for f in fijos if f["pr"] != "sin atribuir")
                sys.stdout.write(f"20 escapes: fixes={len(fijos)} (7 días) atribuidos={con} sin-atribuir={sin}\n")
            else:
                sys.stdout.write(observa_mod.observa_devs(gestion, desde))
        except (ValueError, OSError, subprocess.SubprocessError) as e:
            sys.stderr.write(f"dream.py: {e}\n")
            return 1
        return 0
    if len(args) != 1: return _uso()
    sys.stdout.write(observa_mod.observa(args[0]))
    return 0


DESPACHO = {
    "estado": _cli_una_gestion(estado),
    "preparar": _cli_una_gestion(preparar),
    "ciclo": _cli_una_gestion(ciclo),
    "recalcular": _cli_una_gestion(recalcular),
    "efecto": _cli_efecto,
    "umbrales": _cli_umbrales,
    "pmpo": _cli_una_gestion(pmpo),
    "observa": _cli_observa,
}

_USO_ARGS = {
    "estado": "<gestion>",
    "preparar": "<gestion>",
    "ciclo": "<gestion>",
    "recalcular": "<gestion>",
    "efecto": "<gestion> <clase|clave> <merge>",
    "umbrales": "<gestion> [<gestion> ...]",
    "pmpo": "<gestion>",
    "observa": "<gestion> | devs <gestion> [--desde FECHA] | escapes <gestion>",
}

USO = "".join(
    ("Uso: {prog} " if i == 0 else "     {prog} ")
    + f"{cmd} {_USO_ARGS[cmd]}\n"
    for i, cmd in enumerate(DESPACHO))


def main(argv: list[str]) -> int:
    if len(argv) < 2 or argv[0] not in DESPACHO:
        return _uso()
    try:
        return DESPACHO[argv[0]](argv[1:])
    except _EfectoSinComparar as e:
        sys.stderr.write(f"dream.py: {e}\n")
        return 2
    except ValueError as e:
        sys.stderr.write(f"dream.py: {e}\n")
        return 1
    return 0
