"""MOTOR-REGISTRAR: la única primitiva que abre la PR (de pedido o de línea).

Empuja la rama, reutiliza la PR abierta si ya existe y, si no, la crea. No firma,
no mergea y no cambia la base: solo deja la PR lista para que el motor la
registre por pedido o, si el ticket declaró línea, con `via_linea=True`.
RUST-62: the pure decisions live in `relay request register-pr`; git/gh stay here.
"""
from __future__ import annotations

from core import rust_puente

import worktree.pr_watch as pr_watch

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


def ticket_de(root: str, pid: str, datos: dict, por_id: dict | None = None) -> str | None:
    """Ticket del recibo o, si no lo trae, del lanzamiento con el mismo id."""
    if datos.get("ticket"):
        return datos["ticket"]
    if por_id is None:
        por_id = tickets_por_id(root)
    salida = _decidir("ticket_de", {"recibo_ticket": None, "por_id": por_id, "pid": pid})
    return salida.get("ticket")


_ILEGIBLE = "<ilegible>"  # estado de un recibo que no se pudo leer: fail-closed


def otras_del_ticket(root: str, request_id: str, sha: str, pulls: list[dict]):
    """PRs abiertas ajenas del ticket o con esta cabeza: (pr, rama, pedido, estado).

    Un pedido lanzado sin recibo cuenta como vivo (estado None); un recibo que
    no se puede leer se marca `_ILEGIBLE`. La lista de `pulls` ya viene de
    `_de_la_rama`: aquí no se vuelve a consultar GitHub.
    """
    import messaging.mailbox as inbox  # como en entrega._superseder_entregas_anteriores
    lanzamientos = [e for e in inbox.launch_records(root) if e.get("id")]
    por_id = {e["id"]: e["ticket"] for e in lanzamientos if e.get("ticket")}
    ilegibles: list = []
    por_recibo = {pid: datos for pid, datos, _ruta in nucleo.recibos(root, ilegibles)}
    propios = por_recibo.get(request_id, {})
    ticket = ticket_de(root, request_id, propios, por_id) or request_id
    propia_rama = next((e.get("branch") for e in lanzamientos if e["id"] == request_id),
                       None) or propios.get("branch")
    salida = _decidir("ajenas", {
        "lanzamientos": [{"id": e.get("id"), "ticket": e.get("ticket"), "rama": e.get("branch")}
                         for e in lanzamientos],
        "recibos": [_recibo_lite({**d, "id": pid}) for pid, d in por_recibo.items()],
        "por_id": por_id, "pid": request_id, "ticket": ticket,
        "rama_propia": propia_rama, "sha": sha,
        "pulls": [{"numero": pr.get("number"), "rama": (pr.get("head") or {}).get("ref"),
                   "cabeza": (pr.get("head") or {}).get("sha")} for pr in pulls],
        "ilegibles": [p.stem for p in ilegibles],
    })
    return [(a["numero"], a["rama"], a.get("pedido"), a.get("estado"))
            for a in salida.get("ajenas", [])]


def exigir_unica(root: str, request_id: str, sha: str, pulls: list[dict],
                 *, propia: int | None = None) -> None:
    """Retira la PR del intento vencido; con pedido vivo o duda, rechaza sin crear (decide todo antes de cerrar)."""
    import messaging.mailbox as inbox  # mismo lector que `otras_del_ticket`, sin `_entry` ni red
    lanz = {e.get("id"): e for e in inbox.launch_records(root) if e.get("id")}
    propios = next((d for pid, d, _ in nucleo.recibos(root) if pid == request_id), {})
    entrada = lanz.get(request_id, {})
    if entrada.get("linea") or propios.get("linea"):
        return  # con línea la rama es una y `_registrada` ya reutiliza la PR
    por_id = {pid: e["ticket"] for pid, e in lanz.items() if e.get("ticket")}
    ticket = ticket_de(root, request_id, propios, por_id) or request_id
    project = entrada.get("project") or propios.get("project") or ""
    ajenas = [{"numero": pr, "rama": rama, "pedido": pedido, "estado": estado}
              for pr, rama, pedido, estado
              in otras_del_ticket(root, request_id, sha, pulls)]
    salida = _decidir("exigir", {"ajenas": ajenas, "ticket": ticket, "sha": sha,
                                 "propia": propia})
    for cierre in salida.get("cierres", []):
        pr, pedido = cierre["pr"], cierre["pedido"]
        try:
            pr_watch.gh(project, "pr", "close", str(pr), "--comment",
                        f"reemplazada por el pedido {request_id} (PR-UNICA-POR-CABEZA)")
        except Exception as exc:
            raise ValueError(
                f"no se pudo cerrar la PR #{pr} del pedido {pedido}: {exc}; "
                "no se abre otra PR") from exc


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


