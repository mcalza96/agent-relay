"""Candados: asserts que un diff borra u omite, escaneados por `relay gate` (RUST-41).

Separado de `gate/boundary.py` (R5): la frontera mide capas y topes; esto lee diffs.
"""
from __future__ import annotations

import subprocess

from core import receipt_contract as contrato
from gate.boundary import _puerta


def _resumen(hallados: list, archivos: int = 3) -> str:
    """Una línea para un mensaje: cuántos y en qué archivos."""
    return str(_puerta({"op": "candado.resumir",
                        "hallados": [{"referencia": ref, "ruta": ruta, "linea": linea}
                                     for ref, ruta, linea in hallados],
                        "archivos": archivos})["texto"])


def hallados_en_diff(diff: str, referencia: str, repo) -> list:
    """(referencia, ruta, linea) que el diff borra u omite en tests (RUST-41 R6).

    Chokepoint único del escaneo: el git y la base los pone el llamador; la
    elección de pruebas y el escaneo viven aquí, sobre el binario real.
    """
    pruebas = contrato.pruebas_en_diff(diff, repo)
    if not pruebas:
        return []
    hallados = _puerta({"op": "candado.escanear", "diff": diff,
                        "referencia": referencia, "pruebas": pruebas})["hallados"]
    return [(h["referencia"], h["ruta"], h["linea"]) for h in hallados]


def borrados_de_pr(project: str, base_recibo: str, head: str, git=None) -> list:
    """Asserts que el diff neto contra origin/main borra, con la regla del gate.

    La base del recibo de un retry es el fork viejo: medir contra ella cuenta
    lo que la sincronización trajo de main como si la PR lo hubiera borrado.
    Fail-closed: sin git o sin refs que responder, no se afirma ningún borrado.
    """
    from core import main as refmain
    from worktree.state import git as git_de_repo
    if git is None:
        git = git_de_repo
    try:
        base = refmain.sha(project, git=git)
    except Exception:
        base = ""
    base = base or base_recibo
    if not base:
        return []
    try:
        neto = git(project, "merge-base", base, head)
        diff = git(project, "diff", "--unified=3", neto, head, "--")
    except Exception:
        return []
    return hallados_en_diff(diff, head, project)


def borrados_por_shas(repo: str, shas: list) -> list:
    """(sha, path, line) por cada línea de aserción que los commits borran."""
    out = []
    for sha in shas:
        try:
            diff = subprocess.run(["git", "-C", repo, "show", "--format=", "--unified=3", sha],
                                  capture_output=True, text=True, timeout=30).stdout
        except (OSError, subprocess.SubprocessError):
            continue
        out.extend(hallados_en_diff(diff, sha, repo))
    return out
