"""ENTREGA-ROJO-DE-BASE: un rojo que también falla en la base no traba la entrega.

Una sola regla para las dos vías de `entregar`: el veredicto en caché
(`delivery.deliver`) y el gate encolado (`gate.queue._ejecutar_entrega`), que
es la vía real. Cada rojo se corre sobre la base con el comando rojo
(`gate.runner.rojos_heredados`); si todos fallan igual, hay recibo con los
heredados anotados en `rojo_base`; un rojo nuevo o no concluyente rechaza.
"""
from __future__ import annotations

import re

from worktree import delivery as _entrega


def base_de_main(project: str, sha: str, base: str | None) -> str | None:
    """La base contra la que se atribuye: lo que main tenía, no el intento anterior.

    Un relanzamiento nace con `base` = cabeza de la entrega previa; atribuir ahí
    hereda los defectos de esa rama (RUST-02: el `rojo` roto de la R2 daba None
    en la R4 ya arreglada). Rojo de base es «ya falla en main»: merge-base del
    head con main; sin main local, la base del pedido.
    """
    try:
        # GATE-ENTREGA-SOBRE-MAIN: the delivery gate tests the clean fusion with
        # main, so a red is inherited when the current main already has it.
        _entrega._gate.git(project, "merge-tree", "--write-tree", "--no-messages", _entrega._gate.MAIN, sha)
        hallada = _entrega._gate.git(project, "rev-parse", _entrega._gate.MAIN)
    except Exception:
        try:
            hallada = _entrega._gate.git(project, "merge-base", _entrega._gate.MAIN, sha)
        except Exception:
            return base
    return hallada if isinstance(hallada, str) and re.fullmatch(r"[0-9a-f]{40}", hallada) else base


def entregar_heredando(root: str, request_id: str, project: str, base: str | None, sha: str,
                       exc: ValueError) -> dict | None:
    """Recibo con `rojo_base` si todo el rojo ya falla en main; si no, None."""
    base = base_de_main(project, sha, base)
    heredados = _entrega._gate.rojos_heredados(project, base, exc)
    if heredados is None:
        return None
    _entrega.completar(root, request_id, sha, puerta="gate rojo heredado de la base: " + ", ".join(heredados))
    return _entrega.proyectar_recibo(root, request_id, rojo_base={"tests": heredados, "base": base},
                                     preexistente="rojo heredado de la base: " + ", ".join(heredados))


def veredicto_rojo(root: str, request_id: str, project: str, sha: str, exc: ValueError) -> tuple:
    """(estado, causa) del gate encolado ante rojo: "ok" si todo es heredado, si no "rojo"."""
    base = _entrega.pedido_vivo(root, request_id).get("base")
    if (recibo := entregar_heredando(root, request_id, project, base, sha, exc)) is not None:
        return "ok", "rojo preexistente heredado de la base: " + ", ".join(recibo["rojo_base"]["tests"])
    return "rojo", f"entrega rechazada: gate en rojo sobre {sha[:12]}; no se escribe el recibo. {exc}"
