"""ENTREGA-ROJO-DE-BASE: un rojo que también falla en la base no traba la entrega.

Una sola regla para las dos vías de `entregar`: el veredicto en caché
(`delivery.deliver`) y el gate encolado (`gate.queue._ejecutar_entrega`), que
es la vía real. Cada rojo se corre sobre la base con el comando rojo
(`gate.runner.rojos_heredados`); si todos fallan igual, hay recibo con los
heredados anotados en `rojo_base`; un rojo nuevo o no concluyente rechaza.
"""
from __future__ import annotations

from worktree import delivery as _entrega


def entregar_heredando(root: str, request_id: str, project: str, base: str | None, sha: str,
                       exc: ValueError) -> dict | None:
    """Recibo con `rojo_base` si todo el rojo ya falla en la base; si no, None."""
    heredados = _entrega._gate.rojos_heredados(project, base, exc)
    if heredados is None:
        return None
    _entrega.completar(root, request_id, sha)
    return _entrega.transicionar(root, request_id, rojo_base={"tests": heredados, "base": base})


def veredicto_rojo(root: str, request_id: str, project: str, sha: str, exc: ValueError) -> tuple:
    """(estado, causa) del gate encolado ante rojo: "ok" si todo es heredado, si no "rojo"."""
    base = _entrega.pedido_vivo(root, request_id).get("base")
    if (recibo := entregar_heredando(root, request_id, project, base, sha, exc)) is not None:
        return "ok", "rojo heredado de la base: " + ", ".join(recibo["rojo_base"]["tests"])
    return "rojo", f"entrega rechazada: gate en rojo sobre {sha[:12]}; no se escribe el recibo. {exc}"
