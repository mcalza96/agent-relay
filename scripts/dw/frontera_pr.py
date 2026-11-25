#!/usr/bin/env python3
"""Chequeo de frontera sobre una PR: materializa el head con git y delega en
`frontera` las reglas puras (AST y texto, sin subprocesos).

R5 (M-1077): saca de `registro.py` la parte con git (`_frontera_en` y
`_exigir_frontera`) para que el módulo de reglas siga sin subprocesos. Ambos
llamadores (`registro.py` antes del gate, `cierre.py` en el merge) importan
esta misma comprobación.
"""
from __future__ import annotations

from pathlib import Path
import os
import shutil
import tempfile

from .nucleo import _commit, git


_FRONTERA = "scripts/frontera.txt"


def _frontera_en(project: str, head: str, base: str) -> tuple[str, set, dict, list]:
    """(texto head, violaciones, deuda, crecimientos) del árbol de `head`.

    `frontera.py` es solo AST y texto: el checkout temporal lo hace aquí, con
    git, sin subprocesos dentro del módulo de reglas. Fail-closed si no se
    puede materializar el árbol o si la base tenía frontera y el head no.
    """
    import frontera
    try:
        base_txt = git(project, "show", f"{_commit(project, base)}:{_FRONTERA}")
    except ValueError:
        base_txt = ""
    head_txt = ""
    deuda = {}
    violaciones = set()
    temporal = tempfile.mkdtemp(prefix="frontera-")
    try:
        arbol = os.path.join(temporal, "wt")
        git(project, "worktree", "add", "--detach", arbol, _commit(project, head))
        try:
            raiz = Path(arbol)
            ruta = raiz / _FRONTERA
            head_txt = ruta.read_text(encoding="utf-8") if ruta.is_file() else ""
            deuda = frontera.parse_deuda(head_txt)
            violaciones = frontera.violaciones(raiz)
        finally:
            git(project, "worktree", "remove", "--force", arbol)
    finally:
        shutil.rmtree(temporal, ignore_errors=True)
    if not head_txt and not base_txt:
        return "", set(), {}, []  # legado: el repo aún no tiene el mecanismo
    if not head_txt:
        raise ValueError(f"frontera: el head borró {_FRONTERA}; el mecanismo no se puede borrar")
    return head_txt, violaciones, deuda, frontera.crece(base_txt, head_txt)


def _exigir_frontera(project: str, base: str, head: str, motivo: str | None = None) -> None:
    """Una sola comprobación para registrar-pr y para el merge de respaldo."""
    import frontera
    if not Path(project, _FRONTERA).is_file():
        return  # repo sin el mecanismo en el checkout (legado o fixture)
    texto, violaciones, deuda, crecimientos = _frontera_en(project, head, base)
    if not texto:
        return
    faltan, muertas = frontera.conciliar(deuda, violaciones)
    if faltan or muertas:
        detalle = ([f"violación sin deuda {r} {p}:{d}" for r, p, d in faltan]
                   + [f"entrada muerta {r} {p}:{d}" for r, p, d in muertas])
        raise ValueError("frontera: " + "; ".join(detalle[:8])
                         + ("..." if len(detalle) > 8 else "")
                         + ". El código va en su capa (núcleo, puerto o directorio de adapter) "
                           "o se paga la deuda en la misma PR; no se corre el gate")
    if crecimientos and not frontera.ok_dueno(motivo):
        raise ValueError(f"frontera: la deuda crece sin OK del dueño ({'; '.join(crecimientos[:5])}). "
                         'Repite con --candados-ok "OK del dueño M-NNN: <motivo>" '
                         "(el motivo y la firma quedan en el recibo)")
