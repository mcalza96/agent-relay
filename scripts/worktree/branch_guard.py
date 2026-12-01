"""Guarda única de borrado de ramas: nunca borrar una ref en checkout ajeno.

La comprobación vive aquí y la llaman los seis sitios de retiro; ninguno
repite el parseo de `git worktree list --porcelain`. Tampoco borra una rama
que otro pedido vivo del gestor nombra o sobre la que tiene una PR abierta.
"""
from __future__ import annotations

import os
import sys
from pathlib import Path

from core.records import INBOX
from worktree import state as _nucleo
from worktree.state import git as _git


def _motivo_pedido_vivo(gestion: str | None, ref: str, pedido: str | None,
                        nucleo=None) -> str | None:
    """Motivo si otro pedido vivo del gestor nombra la rama o tiene PR en ella.

    Los recibos son la única fuente. Un pedido terminal (`SIN_ENTREGA`) ya no
    protege nada; el pedido que se retira se excluye por id para que el último
    descarte sí borre la ref. Se revisan `branch` y `rama_pr` y las dos formas
    de PR registrada (`pr`/`pr_branch` y `pr_abierta`/`pr_abierta_rama`).
    """
    if not gestion or not ref.startswith("refs/heads/"):
        return None
    lector = _nucleo if nucleo is None else nucleo
    rama = ref[len("refs/heads/"):]
    for pid, datos, _ruta in lector.recibos(os.path.join(gestion, INBOX)):
        if pid == pedido or datos.get("status") in lector.SIN_ENTREGA:
            continue
        pr = datos.get("pr") or datos.get("pr_abierta")
        rama_pr = (datos.get("pr_branch") or datos.get("pr_abierta_rama")
                   or datos.get("branch"))
        if rama in (datos.get("branch"), datos.get("rama_pr")) or (pr and rama_pr == rama):
            aviso = f"no se borra {ref}: pedido {pid} sigue vivo"
            return f"{aviso} con la PR #{pr} abierta" if pr else aviso
    return None


def delete_branch_if_free(project: str, ref: str, tip: str | None = None, *,
                          excluir: str | None = None, git=None,
                          gestion: str | None = None, pedido: str | None = None,
                          nucleo=None) -> str | None:
    """Borra `ref` solo si no la usa otro worktree ni otro pedido vivo.

    Cada bloque `worktree <dir>` / `branch <ref>` de la salida porcelana cuenta
    como checkout. `excluir` es el directorio que se está retirando (ya puede
    no existir) y `tip` conserva la comparación de `update-ref -d` contra el
    SHA leído antes del retiro. `gestion` y `pedido` activan la guarda de
    recibos: el pedido que se retira no se cuenta a sí mismo.

    Devuelve None si borró o si la ref ya no existía. Si hay otro uso, no toca
    nada, lo dice por stderr y devuelve el motivo.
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
    motivo = (f"no se borra {ref}: sigue en checkout en {ajeno}" if ajeno is not None
              else _motivo_pedido_vivo(gestion, ref, pedido, nucleo=nucleo))
    if motivo is not None:
        print(motivo, file=sys.stderr)
        return motivo
    args = ("update-ref", "-d", ref) + ((tip,) if tip else ())
    ejecutar(project, *args)
    return None
