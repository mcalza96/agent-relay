"""Guarda única de borrado de ramas: nunca borrar una ref en checkout ajeno.

La comprobación vive aquí y la llaman los seis sitios de retiro; ninguno
repite el parseo de `git worktree list --porcelain`.
"""
from __future__ import annotations

import sys
from pathlib import Path

from dw.nucleo import git as _git


def delete_branch_if_free(project: str, ref: str, tip: str | None = None, *,
                          excluir: str | None = None, git=None) -> str | None:
    """Borra `ref` solo si ningún otro worktree la tiene en checkout.

    Cada bloque `worktree <dir>` / `branch <ref>` de la salida porcelana cuenta
    como checkout. `excluir` es el directorio que se está retirando (ya puede
    no existir) y `tip` conserva la comparación de `update-ref -d` contra el
    SHA leído antes del retiro.

    Devuelve None si borró o si la ref ya no existía. Si otro worktree tiene la
    ref, no toca nada, lo dice por stderr y devuelve el motivo.
    """
    ejecutar = _git if git is None else git
    porcelana = ejecutar(project, "worktree", "list", "--porcelain")
    directorio, ajeno = None, None
    for linea in porcelana.splitlines():
        if linea.startswith("worktree "):
            directorio = linea[len("worktree "):]
        elif linea.startswith("branch ") and linea[len("branch "):] == ref:
            if (directorio is None or excluir is None
                    or Path(directorio).resolve() != Path(excluir).resolve()):
                ajeno = directorio or "desconocido"
                break
    if ajeno is not None:
        motivo = f"no se borra {ref}: sigue en checkout en {ajeno}"
        print(motivo, file=sys.stderr)
        return motivo
    args = ("update-ref", "-d", ref) + ((tip,) if tip else ())
    ejecutar(project, *args)
    return None
