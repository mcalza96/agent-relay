#!/usr/bin/env python3
"""LINEA-ROJA-BLOQUEA: única consulta de rojo real sobre el head de una línea.

La usan `lanzables` (no lanza devs sobre una línea roja) y, con la misma firma,
HITOS-DECLARADOS (`linea-verde:`). No corre suites: lee el veredicto ya
registrado para el tree del head con `repite.rojo_en_arbol`, el mismo lector
del gate. Sin línea, sin repo o sin git, responde None (best-effort).
"""
from __future__ import annotations

import os


def linea_roja(gestion: str, linea: str) -> str | None:
    """«línea X roja» si el tree del head tiene fila roja real; si no, None."""
    if not linea:
        return None
    try:
        import proyectos
        from dw import repite
        from dw.nucleo import git, line
        repo = next((e["repo"] for e in proyectos.leer().values()
                     if os.path.realpath(e.get("gestion", "")) == os.path.realpath(gestion)), None)
        if not repo:
            return None
        branch = line(os.path.join(gestion, "inbox"), linea).get("branch")
        if not branch:
            return None
        head = git(repo, "rev-parse", f"refs/heads/{branch}")
        tree = git(repo, "rev-parse", f"{head}^{{tree}}")
    except Exception:  # sin línea, sin repo o sin git no se bloquea por rojo
        return None
    return f"línea {linea} roja" if repite.rojo_en_arbol(repo, tree) is not None else None
