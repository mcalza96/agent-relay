#!/usr/bin/env python3
"""GATE-NO-REPITE: rojo real por árbol, escape `--regate` y head movido.

Extraído de `dw/gate.py` para que ese módulo (R5) y `gate_cola.py` no crezcan:
`gate.py` re-exporta los nombres de caché de rojo-sin-fix, así que los dobles
que parchean `dw_gate.*` siguen viendo las llamadas (`_puerta` perezoso).
"""
from __future__ import annotations

from datetime import datetime
from pathlib import Path
import json
import os

from .origen import _registrar_gate  # re-export: gate.py lo expone a cierre/registro

# Motivos de infraestructura: nunca se cachean como rojo real. `sin-conteo` ya
# no se escribe tras GATE-RESULTADO-UNICO, pero las filas históricas se leen.
INFRA = ("sin-conteo", "sin-resultados", "error", "tope", "conteo-ambiguo")


class HeadMovido(Exception):
    """El head registrado de la PR cambió durante el gate."""


def _puerta():
    from . import gate
    return gate


def _ruta_cache_rojo(project: str) -> Path:
    """Ruta de la caché de rojo-sin-fix por par (base, head)."""
    g = _puerta()
    return Path(g.git(project, "rev-parse", "--path-format=absolute", "--git-common-dir")) / "scrum-rojo-verde"


def _rojo_cacheado(project: str, base: str, head: str) -> str | None:
    """Veredicto cacheado para el par (base, head), o None si nunca corrió."""
    ruta = _ruta_cache_rojo(project)
    if not ruta.is_file():
        return None
    for linea in ruta.read_text().splitlines():
        try:
            fila = json.loads(linea)
        except ValueError:
            continue
        if isinstance(fila, dict) and fila.get("base") == base and fila.get("head") == head:
            return fila.get("veredicto")
    return None


def _cachear_rojo(project: str, base: str, head: str, veredicto: str, motivo: str | None = None) -> None:
    fila: dict = {"base": base, "head": head, "veredicto": veredicto}
    if motivo is not None:
        fila["motivo"] = motivo
    with _ruta_cache_rojo(project).open("a") as f:
        f.write(json.dumps(fila, ensure_ascii=False) + "\n")


def rojo_real(fila: dict) -> bool:
    """Rojo real sobre el resultado único: conteo del JUnit y fallos nombrados."""
    return (fila.get("resultado") == "rojo" and fila.get("modo") != "cache"
            and isinstance(fila.get("tests"), dict) and bool(fila.get("fallos"))
            and not any(m in str(fila.get("motivo") or "") for m in INFRA))


def rojo_por_arbol(filas: list, tree: str) -> dict | None:
    """Último resultado real sobre `tree`: rojo, o None si hubo verde completo después."""
    f = next((f for f in reversed(filas) if f.get("tree") == tree
              and (rojo_real(f) or (f.get("resultado") == "ok" and
                                    f.get("modo") == "completa" and _puerta().verde(f)))), None)
    return f if f is not None and rojo_real(f) else None


def rojo_en_arbol(project: str, tree: str) -> dict | None:
    """Best-effort: si la gestión está rota, el gate sigue (DREAM-UMBRALES §0)."""
    try:
        g = _puerta()
        return rojo_por_arbol(g._filas_gate(project), tree)
    except Exception:
        return None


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
