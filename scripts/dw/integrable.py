"""MOTOR-RETENER: único punto donde se decide si un pedido entregado puede integrarse
por razones que no son de git.

Una condición nueva se agrega en `exigir` y en ningún otro lugar: `integrate` la
llama una sola vez, después de comprobar el estado del recibo. `retener` y
`soltar` son los únicos escritores del campo `retenido`, y pasan por
`transicionar` (TABLA sin cambios, recibo siempre `delivered`).
"""
from __future__ import annotations

from .transicion import transicionar


def exigir(root: str, entry: dict, data: dict) -> None:
    """Rechaza la integración si el recibo está retenido; no escribe nada."""
    motivo = data.get("retenido")
    if motivo:
        raise ValueError(f"retenido: {motivo}")


def retener(root: str, id: str, motivo: str) -> dict:
    """Deja el motivo en el recibo sin cambiar su estado."""
    return transicionar(root, id, None, retenido=motivo)


def soltar(root: str, id: str) -> dict:
    """Quita el motivo y despierta al consumidor del motor, si existe."""
    recibo = transicionar(root, id, None, _quitar=("retenido",))
    try:
        import motor  # noqa: F401 — solo comprueba que el consumidor existe
    except ImportError:
        return recibo
    import proyectos
    proyectos.suelto("motor", root)
    return recibo
