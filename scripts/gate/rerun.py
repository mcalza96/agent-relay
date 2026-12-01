#!/usr/bin/env python3
"""Head movido durante el gate: `verificar_head` deja fila `reemplazado` y corta.

MAIN-ROJO-UNA-REGLA: aquí ya no vive ninguna caché de rojos; el rojo por árbol sale
del libro (`worktree/evidence.py`).
"""
from __future__ import annotations

from datetime import datetime
import os

from worktree.origin import _registrar_gate  # re-export: gate.py lo expone a cierre/registro


class HeadMovido(Exception):
    """El head registrado de la PR cambió durante el gate."""


def _puerta():
    from gate import runner as gate
    return gate


def verificar_head(pedido: dict, *, actual: str | None = None) -> None:
    """Si el PR ya no está en el head registrado, deja fila `reemplazado` y corta.

    `registrado` es el sha gateado del pedido; `actual`, el observado en esta
    fase o el que se pasa tras la suite (sin consultar de nuevo). Solo aplica al
    registro. El cupo lo libera el `con_turno` del llamador; la fila no es rojo
    ni cuenta como devolución en pulso (`etapa: reemplazado` no es entrega).
    """
    registrado = pedido.get("sha") or (pedido.get("observado") or {}).get("pr_head")
    actual = actual or (pedido.get("observado") or {}).get("pr_head")
    pr = pedido.get("pr")
    if pr is None or not registrado or not actual or actual == registrado:
        return
    g = _puerta()
    fila = {"inicio": datetime.now().astimezone().isoformat(timespec="seconds"),
            "proyecto": os.path.basename(os.path.abspath(pedido["project"])),
            "ticket": pedido.get("ticket"), "pr": pr, "etapa": "reemplazado",
            "sha": registrado, "tree": g.git(pedido["project"], "rev-parse", f"{registrado}^{{tree}}"),
            "resultado": "reemplazado", "modo": "reemplazado", "fallos": [],
            "registrado": registrado, "actual": actual}
    _registrar_gate(pedido["project"], fila)
    raise HeadMovido(f"el head del PR #{pr} cambió durante el gate "
                     f"({registrado[:12]} → {actual[:12]}); no se registra")


def main(argv=None) -> int:
    """El puente de una línea llama a main(argv) al correr como script."""
    return 0
