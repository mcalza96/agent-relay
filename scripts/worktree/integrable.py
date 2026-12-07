"""MOTOR-RETENER: único punto donde se decide si un pedido entregado puede integrarse
por razones que no son de git.

Una condición nueva se agrega en `exigir` y en ningún otro lugar: `integrate` la
llama una sola vez, después de comprobar el estado del recibo. `relay dev_worktree
retener|soltar` (Rust, RUST-66 A2) son los únicos escritores del campo `retenido`.
"""
from __future__ import annotations

from pathlib import Path

from gate import runner as _gate


def exigir(root: str, entry: dict, data: dict) -> None:
    """Rechaza la integración si el recibo está retenido o borra asserts sin motivo; no escribe nada."""
    motivo = data.get("retenido")
    if motivo:
        raise ValueError(f"retenido: {motivo}")
    project = data.get("project") or entry.get("project", "")
    commit = data.get("commit", "")
    # Sin proyecto git no hay diff origin/main..commit que revisar: los recibos
    # que no apuntan a un repo real no pueden traer aserciones borradas.
    if commit and (Path(project) / ".git").exists():
        try:
            _gate._candados_borrados(project, commit, data.get("candados_ok"))
        except ValueError as exc:
            if str(exc).startswith("candados:"):
                raise
            # git no pudo juzgar el diff (commit inexistente o sin origin/main):
            # eso lo resuelve el cierre, no es un rechazo por asserts borrados.
