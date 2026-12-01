#!/usr/bin/env python3
"""CIERRA-TRAILER: una PR directa (sin pedido ni recibo) cierra su fila con el
trailer `Cierra: <TICKET>` en el commit que llega a `origin/main`. Solo la
última parte del ticket lo lleva (dueño 2026-11-26)."""
from __future__ import annotations

from core import main as refmain
from core import paths as _paths  # rutas del paquete movido
import os
import subprocess
import sys

sys.path.insert(0, str(_paths.SCRIPTS))
import core.config as gmod  # noqa: E402
import core.projects as proyectos  # noqa: E402


def leer(repo: str) -> set[str]:
    """Tickets con trailer `Cierra:` en algún commit de `origin/main`."""
    try:
        ret = subprocess.run(["git", "-C", repo, "log", refmain.REMOTO,
                              "--format=%(trailers:key=Cierra,valueonly)"],
                             capture_output=True, text=True, timeout=30)
    except Exception:
        return set()
    return set((ret.stdout or "").split()) if ret.returncode == 0 else set()


def repo_de(gr: str) -> str | None:
    """Repo de la aplicación de esta gestión; misma resolución para todas las fuentes."""
    real = os.path.realpath(gmod.raiz_gestion(gr))
    return next((e["repo"] for e in proyectos.lista() if e.get("gestion")
                 and os.path.realpath(e["gestion"]) == real and e.get("repo")), None)


def cerrado(ticket: str, gr: str, ambito=None) -> bool:
    """`ambito` es el `_Ascendientes` activo de status: una lectura por repo y pasada."""
    repo = repo_de(gr)
    if repo is None:
        return False
    if ambito is None:
        return ticket in leer(repo)
    memo = ambito.__dict__.setdefault("cierres", {})
    if repo not in memo:
        memo[repo] = leer(repo)
    return ticket in memo[repo]
