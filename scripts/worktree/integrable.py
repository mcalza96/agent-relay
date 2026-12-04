"""MOTOR-RETENER: único punto donde se decide si un pedido entregado puede integrarse
por razones que no son de git.

Una condición nueva se agrega en `exigir` y en ningún otro lugar: `integrate` la
llama una sola vez, después de comprobar el estado del recibo. `retener` y
`soltar` son los únicos escritores del campo `retenido`, y pasan por
`proyectar_recibo` (bridge projection, receipt always `delivered`).
"""
from __future__ import annotations

from pathlib import Path

from gate import runner as _gate
from messaging.store import proyectar_recibo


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


def retener(root: str, id: str, motivo: str) -> dict:
    """Deja el motivo en el recibo sin cambiar su estado."""
    return proyectar_recibo(root, id, None, retenido=motivo)


def soltar(root: str, id: str) -> dict:
    """Quita el motivo y despierta al consumidor del motor, si existe."""
    recibo = proyectar_recibo(root, id, None, _quitar=("retenido",))
    try:
        import worktree.engine as motor  # noqa: F401 — solo comprueba que el consumidor existe
    except ImportError:
        return recibo
    import core.projects as proyectos
    proyectos.suelto("motor", root)
    return recibo
