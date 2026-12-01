"""MOTOR-REGISTRAR: la única primitiva que abre la PR (de pedido o de línea).

Empuja la rama, reutiliza la PR abierta si ya existe y, si no, la crea. No firma,
no mergea y no cambia la base: solo deja la PR lista para que el motor la
registre por pedido o, si el ticket declaró línea, con `via_linea=True`.
"""
from __future__ import annotations

from core import main as refmain
import re

import worktree.pr_watch as pr_watch

from worktree import lines as lineas; from worktree import state as nucleo; from worktree import transition as transicion

_NUMERO = re.compile(r"/pull/(\d+)\s*$")


def git(repo: str, *args: str) -> str:
    """Único punto de los comandos git de este módulo; delega en `nucleo.git`."""
    return nucleo.git(repo, *args)


def _pedidos(root: str, linea: str) -> list[tuple[str, str, str]]:
    """(pedido, ticket, commit) de los integrados vivos de la línea."""
    return [(d.get("id") or pid, d.get("ticket") or d.get("id") or pid,
             d.get("linea_integrada") or d.get("commit") or "")
            for pid, d, _ in nucleo.recibos(root)
            if d.get("linea") == linea and d.get("status") not in nucleo.FINAL
            and d.get("linea_integrada")]


def _registrada(root: str, linea: str, project: str):
    """PR de la línea ya registrada en un recibo y aún abierta en GitHub."""
    pr = lineas._pr_abierta_de_linea(root, linea)
    if pr is None:
        return None
    try:
        identidad = pr_watch.pull_identity(project, pr, require_open=True)
    except ValueError:
        return None
    return pr, identidad["pr_head"]


def _de_la_rama(project: str, branch: str):
    """((pr, sha) o None, pulls): la PR de esta rama y la consulta ya hecha."""
    url = git(project, "config", "--get", "remote.origin.url")
    nombre, pulls = pr_watch._pulls(project, pr_watch._origin_name(url.strip()))
    for pr in pulls:
        head = pr.get("head") or {}
        if head.get("ref") == branch:
            return (pr["number"], head["sha"]), pulls
    return None, pulls


def _crear(project: str, branch: str, titulo: str, cuerpo: str) -> int:
    salida = pr_watch._gh(project, "pr", "create", "--base", refmain.NOMBRE,
                          "--head", branch, "--title", titulo, "--body", cuerpo)
    encontrado = _NUMERO.search(salida.strip())
    if encontrado is None:
        raise ValueError(f"gh no devolvió el número de la PR creada: {salida.strip()!r}")
    return int(encontrado.group(1))


def tickets_por_id(root: str) -> dict[str, str]:
    """id → ticket según el log de lanzamientos; completa recibos escritos sin `ticket`."""
    return {e["id"]: e["ticket"] for e in nucleo.launch_records(root)
            if e.get("id") and e.get("ticket")}


def ticket_de(root: str, pid: str, datos: dict, por_id: dict | None = None) -> str | None:
    """Ticket del recibo o, si no lo trae, del lanzamiento con el mismo id."""
    if datos.get("ticket"):
        return datos["ticket"]
    por_id = tickets_por_id(root) if por_id is None else por_id
    return por_id.get(pid)


_ILEGIBLE = "<ilegible>"  # estado de un recibo que no se pudo leer: fail-closed


def otras_del_ticket(root: str, request_id: str, sha: str, pulls: list[dict]):
    """PRs abiertas ajenas del ticket o con esta cabeza: (pr, rama, pedido, estado).

    Un pedido lanzado sin recibo cuenta como vivo (estado None); un recibo que
    no se puede leer se marca `_ILEGIBLE`. La lista de `pulls` ya viene de
    `_de_la_rama`: aquí no se vuelve a consultar GitHub.
    """
    import messaging.mailbox as inbox  # como en entrega._superseder_entregas_anteriores
    lanzamientos = {e["id"]: e for e in inbox.launch_records(root) if e.get("id")}
    por_id = {pid: e["ticket"] for pid, e in lanzamientos.items() if e.get("ticket")}
    ilegibles = []
    por_recibo = {pid: datos for pid, datos, _ruta in nucleo.recibos(root, ilegibles)}
    propios = por_recibo.get(request_id, {})
    ticket = ticket_de(root, request_id, propios, por_id) or request_id
    propia_rama = lanzamientos.get(request_id, {}).get("branch") or propios.get("branch")
    malos = {path.stem for path in ilegibles}
    por_rama = {}
    for pid, datos in lanzamientos.items():
        rama = datos.get("branch")
        if pid == request_id or not rama:
            continue
        if datos.get("ticket") == ticket or ticket_de(root, pid, datos, por_id) == ticket:
            estado = por_recibo.get(pid, {}).get("status")
            por_rama[rama] = (pid, _ILEGIBLE if pid in malos else estado)
    for pid, datos in por_recibo.items():
        rama = datos.get("branch")
        if pid != request_id and pid not in lanzamientos and rama and datos.get("ticket") == ticket:
            por_rama[rama] = (pid, datos.get("status"))
    encontradas = []
    for pr in pulls:
        head = pr.get("head") or {}
        rama, cabeza = head.get("ref"), head.get("sha")
        if propia_rama and rama == propia_rama:  # la propia PR nunca es ajena
            continue
        pedido, estado = por_rama.get(rama, (None, None))
        if pedido is None and cabeza != sha:
            continue
        encontradas.append((pr["number"], rama, pedido, estado))
    return encontradas


def exigir_unica(root: str, request_id: str, sha: str, pulls: list[dict],
                 *, propia: int | None = None) -> None:
    """Retira la PR del intento vencido; con pedido vivo o duda, rechaza sin crear."""
    import messaging.mailbox as inbox  # mismo lector que `otras_del_ticket`, sin `_entry` ni red
    lanz = {e.get("id"): e for e in inbox.launch_records(root) if e.get("id")}
    propios = next((d for pid, d, _ in nucleo.recibos(root) if pid == request_id), {})
    entrada = lanz.get(request_id, {})
    if entrada.get("linea") or propios.get("linea"):
        return  # con línea la rama es una y `_registrada` ya reutiliza la PR
    por_id = {pid: e["ticket"] for pid, e in lanz.items() if e.get("ticket")}
    ticket = ticket_de(root, request_id, propios, por_id) or request_id
    project = entrada.get("project") or propios.get("project") or ""
    for pr, rama, pedido, estado in otras_del_ticket(root, request_id, sha, pulls):
        if propia is not None and pr == propia:
            continue
        if estado == _ILEGIBLE:
            raise ValueError(
                f"no se pudo leer el estado del pedido {pedido} del ticket {ticket}; "
                "no se cierra ni se abre otra PR")
        if pedido is not None and estado in nucleo.SIN_ENTREGA:
            try:
                pr_watch.gh(project, "pr", "close", str(pr), "--comment",
                            f"reemplazada por el pedido {request_id} (PR-UNICA-POR-CABEZA)")
            except Exception as exc:
                raise ValueError(
                    f"no se pudo cerrar la PR #{pr} del pedido {pedido}: {exc}; "
                    "no se abre otra PR") from exc
            continue
        if pedido is not None:
            raise ValueError(
                f"el ticket {ticket} ya tiene la PR #{pr} abierta por el pedido {pedido}, "
                "que sigue vivo; descarta uno de los dos pedidos; no se abre otra PR")
        raise ValueError(
            f"la PR #{pr} ya tiene la cabeza {sha}; ciérrala o registra esa; "
            "no se abre otra PR")


def rama_de_pr(root: str, ticket: str):
    """(rama, pr) de la PR viva del ticket; None si el ticket no tiene PR registrada.

    El recibo y el log de lanzamientos son las únicas fuentes: el lanzamiento no
    consulta GitHub. La PR abierta se verifica después en `asegurar` contra las
    pulls de `origin`. Un recibo viejo sin `ticket` se resuelve por su `id`.
    """
    por_id = tickets_por_id(root)
    for pid, datos, _ruta in nucleo.recibos(root):
        if ticket_de(root, pid, datos, por_id) != ticket or datos.get("status") in nucleo.FINAL:
            continue
        pr = datos.get("pr") or datos.get("pr_abierta")
        rama = (datos.get("pr_branch") or datos.get("pr_abierta_rama")
                or datos.get("branch"))
        if pr and rama:
            return rama, pr
    return None


def reusar_rama(root: str, entry: dict) -> dict:
    """RETRY-MISMA-PR: un --retry con PR abierta trabaja en la rama de esa PR.

    Primitiva común: la llama el lanzador antes de `prepare` y `asegurar` antes
    de empujar, así pedido y PR apuntan a la misma rama sin parchear al PM.
    """
    if entry.get("linea") or not entry.get("retry"):
        return entry
    encontrada = rama_de_pr(root, entry.get("ticket") or entry["id"])
    if encontrada is None:
        return entry
    rama, pr = encontrada
    entry.update(rama_pr=rama, branch=rama, pr_retry=pr)
    return entry


def _objetivo(root: str, nombre: str):
    """(project, branch, directory, pedidos, es_linea) de una línea o un pedido."""
    if nucleo._line_path(root, nombre).is_file():
        ln = nucleo.line(root, nombre)
        return ln["project"], ln["branch"], ln["directory"], _pedidos(root, nombre), True
    entry = reusar_rama(root, nucleo._entry(root, nombre))
    ticket = entry.get("ticket") or nombre
    return (entry["project"], entry["branch"], entry["directory"],
            [(nombre, ticket, "")], False)


def asegurar(root: str, nombre: str) -> tuple[int, str]:
    """(pr, sha) de la PR abierta de la línea o del pedido, creándola si no existe."""
    project, branch, directory, pedidos, es_linea = _objetivo(root, nombre)
    sha = git(directory, "rev-parse", "HEAD")
    git(project, "push", "origin", branch)
    registrada = _registrada(root, nombre, project) if es_linea else None
    # Igual que antes: con registro de línea no se vuelve a consultar `pulls`.
    if registrada is not None:
        existente, pulls = registrada, []
    else:
        existente, pulls = _de_la_rama(project, branch)
    if not es_linea:
        # PR-UNICA-POR-CABEZA: retira la PR vencida antes de crear la nueva; la
        # lista de pulls es la que ya trajo `_de_la_rama` (una sola consulta).
        exigir_unica(root, nombre, sha, pulls,
                     propia=existente[0] if existente is not None else None)
    if existente is not None:
        resultado = existente
    else:
        titulo = ", ".join(dict.fromkeys(ticket for _id, ticket, _sha in pedidos))
        cuerpo = "\n".join(f"- {ticket} ({pid}) {entregado or sha}"
                           for pid, ticket, entregado in pedidos)
        resultado = _crear(project, branch, titulo, cuerpo), sha
    if not es_linea:
        # RETRY-PR-UNICA: anotar apenas se conoce la PR, antes de `register_pr`.
        # No usar `pr`: `motor_registrar.aplica` lo lee como «ya registrado».
        transicion.transicionar(root, nombre, None,
                                pr_abierta=resultado[0], pr_abierta_rama=branch)
    return resultado
