"""Prefirma mecánica de una PR: siete chequeos que deciden antes de avisar al PO.

Puente fino (RUST-43): el git y los umbrales se recogen aquí; las reglas
viven en `relay rules` (`presign.chequear`, `diff.parsear`). `chequear` es
la única entrada: devuelve los hallazgos separados en los que devuelven la
PR al PM (`devoluciones`) y los que solo se citan en el aviso (`avisos`).
"""
from __future__ import annotations

import os
import subprocess

import gate.lock_scan as candados
from core import rust_puente
from core.layout import MODULES
from core.receipt_contract import es_test
from worktree.state import git


def _texto(project: str, rev: str, ruta: str) -> str | None:
    """Contenido de un archivo en una revisión; None si no existe ahí."""
    try:
        return git(project, "show", f"{rev}:{ruta}")
    except Exception:
        return None


def _ruta_modulo(nombre: str) -> str | None:
    entrada = MODULES.get(nombre)
    if not entrada:
        return None
    paquete, modulo = entrada
    return f"scripts/{paquete}/{modulo}.py" if modulo != "__init__" else f"scripts/{paquete}/__init__.py"


def chequear(project: str, base: str, head: str, *, commits=()) -> dict:
    """Corre los siete chequeos sobre `base...head` en el binario.

    Devuelve `ok`, `detalles` (una línea por chequeo, para «prefirma: ok»),
    `devoluciones` (hallazgos que devuelven la PR al PM) y `avisos` (lo que se
    cita en el aviso al PO sin devolver).
    """
    vacio = {"ok": True, "detalles": [], "devoluciones": [], "avisos": []}
    if not os.path.exists(os.path.join(project, ".git")):
        return vacio
    try:  # dobles con repo real pero shas falsos: no hay diff que medir
        git(project, "rev-parse", "--verify", f"{base}^{{commit}}")
        git(project, "rev-parse", "--verify", f"{head}^{{commit}}")
    except Exception:
        return vacio
    bruto = git(project, "diff", "--unified=3", f"{base}...{head}", "--")
    archivos = rust_puente.llamar("rules", {"op": "diff.parsear", "diff": bruto})["archivos"]
    commits = list(commits) or [head]
    borrados = candados.borrados_por_shas(project, commits)

    fusion = subprocess.run(
        ["git", "-C", project, "merge-tree", "--write-tree", "--no-messages",
         "--name-only", base, head], capture_output=True, text=True)
    conflictos = [l for l in fusion.stdout.splitlines()[1:] if l.strip()] if fusion.returncode == 1 else []
    if fusion.returncode not in (0, 1):
        conflictos = [(fusion.stderr.strip() or "no se pudo pre-chequear la fusión")]

    try:
        deuda_txt = git(project, "show", f"{head}:scripts/frontera.txt")
    except Exception:
        deuda_txt = ""
    modulos = {}
    for nombre in MODULES:
        ruta = _ruta_modulo(nombre)
        if ruta is not None:
            modulos[nombre] = ruta
    entrada = {
        "archivos": archivos,
        "textos": {ruta: {"base": _texto(project, base, ruta),
                          "head": _texto(project, head, ruta)} for ruta in archivos},
        "deuda_txt": deuda_txt,
        "conflictos": conflictos,
        "borrados_resumen": candados._resumen(borrados),
        "borrados": [list(b) for b in borrados],
        "es_test": {ruta: es_test(project, ruta) for ruta in archivos},
        "modulos": modulos,
    }
    return rust_puente.llamar("rules", {"op": "presign.chequear", "entrada": entrada})


