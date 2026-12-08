"""MOTOR-REGISTRAR: la única primitiva que abre la PR (de pedido o de línea).

Empuja la rama, reutiliza la PR abierta si ya existe y, si no, la crea. No firma,
no mergea y no cambia la base: solo deja la PR lista para que el motor la
registre por pedido o, si el ticket declaró línea, con `via_linea=True`.
RUST-62: the pure decisions live in `relay request register-pr`; git/gh stay here.
"""
from __future__ import annotations

from core import rust_puente

from worktree import state as nucleo



def _decidir(op: str, payload: dict):  # a binary decision; its rejection is a ValueError
    salida = rust_puente.llamar("request register-pr", {"op": op, **payload})
    if isinstance(salida, dict) and salida.get("error"):
        raise ValueError(salida["error"])
    return salida


def _recibo_lite(datos: dict) -> dict:  # the receipt fields the binary reads
    return {"id": datos.get("id"), "ticket": datos.get("ticket"), "rama": datos.get("branch"),
            "estado": datos.get("status"), "pr": datos.get("pr"),
            "pr_rama": datos.get("pr_branch") or datos.get("pr_abierta_rama"),
            "pr_abierta": datos.get("pr_abierta"),
            "pr_abierta_rama": datos.get("pr_abierta_rama")}


def git(repo: str, *args: str) -> str:
    """Único punto de los comandos git de este módulo; delega en `nucleo.git`."""
    return nucleo.git(repo, *args)


def tickets_por_id(root: str) -> dict[str, str]:
    """id → ticket según el log de lanzamientos; completa recibos escritos sin `ticket`."""
    return {e["id"]: e["ticket"] for e in nucleo.launch_records(root)
            if e.get("id") and e.get("ticket")}


def rama_de_pr(root: str, ticket: str):
    """(rama, pr) de la PR viva del ticket; None si el ticket no tiene PR registrada.

    El recibo y el log de lanzamientos son las únicas fuentes: el lanzamiento no
    consulta GitHub. La PR abierta se verifica después en `asegurar` contra las
    pulls de `origin`. Un recibo viejo sin `ticket` se resuelve por su `id`.
    """
    por_id = tickets_por_id(root)
    salida = _decidir("rama_de_pr", {
        "recibos": [_recibo_lite({**datos, "id": pid})
                    for pid, datos, _ruta in nucleo.recibos(root)],
        "por_id": por_id, "ticket": ticket})
    if salida.get("ninguna"):
        return None
    return salida["rama"], salida["pr"]


def reusar_rama(root: str, entry: dict) -> dict:
    """RETRY-MISMA-PR: un --retry con PR abierta trabaja en la rama de esa PR.

    Primitiva común: la llama el lanzador antes de `prepare` y `asegurar` antes
    de empujar, así pedido y PR apuntan a la misma rama sin parchear al PM.
    """
    salida = _decidir("reusar_rama", {
        "retry": bool(entry.get("retry")), "linea": entry.get("linea"),
        "recibos": [_recibo_lite({**datos, "id": pid})
                    for pid, datos, _ruta in nucleo.recibos(root)],
        "por_id": tickets_por_id(root), "ticket": entry.get("ticket") or entry["id"]})
    if salida.get("ninguno"):
        return entry
    entry.update(rama_pr=salida["rama_pr"], branch=salida["branch"],
                 pr_retry=salida["pr_retry"])
    return entry


