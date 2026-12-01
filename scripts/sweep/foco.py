#!/usr/bin/env python3
"""El juez de coherencia del ancla, corrido una vez por pasada del barrido.

FOCO-COHERENTE R2: vivía en `sweep.py`, que solo llama a `foco_coherente`.
Archiva, corre `check_dir` y avisa al PO con dedup por huella de los flags.
"""
from __future__ import annotations

import hashlib
import json
import os

import gestion
import ruteo


FOCO_HUELLA = ".foco-coherente.json"
TOPE_AVISO_FOCO = 20


def foco_coherente(repo: str, root: str, *, enviar=None, archivar=None, checar=None) -> list[str]:
    """`archivar` + `check_dir` una vez por pasada; `[aviso]` al PO dedup por huella."""
    if not os.path.isdir(root):
        return []
    try:
        foco = os.path.join(gestion.raiz_gestion(repo), "focus")
    except Exception:
        return []
    if not os.path.isfile(os.path.join(foco, "PROJECT.md")):
        return []
    if gestion.en_suite() and (archivar is None or checar is None):
        return []  # la suite nunca escribe la gestión real
    try:
        import focus
        movidos = (archivar or focus.archivar)(foco)
        flags = (checar or (lambda carpeta: focus.check_dir(carpeta, 60, 12000)))(foco)
        flags = list(flags) + focus.durables_inactivas(foco)  # FOCO-CADUCA: aviso semanal
    except Exception as exc:
        return [f"foco: juez no disponible ({exc})"]
    huella = hashlib.sha256("\n".join(sorted(flags)).encode("utf-8")).hexdigest()
    marca = os.path.join(root, FOCO_HUELLA)
    try:
        with open(marca, encoding="utf-8") as f:
            previo = json.load(f)
    except (OSError, ValueError):
        previo = {}
    try:
        with open(marca, "w", encoding="utf-8") as f:
            json.dump({"huella": huella}, f)
    except OSError:
        pass
    salidas = [f"foco: {len(movidos)} movidos, {len(flags)} flags"]
    if not flags or (isinstance(previo, dict) and previo.get("huella") == huella):
        return salidas
    visibles = flags[:TOPE_AVISO_FOCO]
    texto = "[aviso] foco coherente (flags que nadie corrigió): " + "; ".join(visibles)
    if len(flags) > len(visibles):
        texto += f" · +{len(flags) - len(visibles)} más"
    try:
        (enviar or ruteo.enviar)(root, "decision", "barrido", texto)
    except Exception:
        pass  # un aviso fallido nunca tumba la pasada
    return salidas + [f"foco: aviso al PO con {len(flags)} flags"]
