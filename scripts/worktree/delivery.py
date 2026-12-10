"""Entrega de un pedido (prepare/deliver) y validación de su base."""
from __future__ import annotations

from contextlib import suppress
from pathlib import Path
import json
import os
import sys
from gate import runner as _gate
from worktree import evidence as _evidencia
from worktree import early_rules as _tempranas
from worktree.pr_boundary import _conciliar_frontera
from worktree.state import _commit, _entry, clase_del_pedido, git, receipt
from core.receipt_contract import avisar as _avisar, transicionar as _transicionar

def _blob(project: str, base: str, relative: str) -> str:
    """Contenido de una entrada en el commit base; el lote se lee aquí, dentro de la costura."""
    from worktree.state import _lote_de
    contenido = _lote_de(project, base).get(relative)
    if contenido is None:
        raise ValueError(f"la entrada canónica debe estar commiteada en main: {relative}")
    return contenido


def _motor(op: str, **payload) -> dict:
    from core import rust_puente
    answer = rust_puente.llamar("motor", {"op": op, **payload})
    if answer.get("refusal"):
        raise ValueError(answer["refusal"])
    return answer


def pedido_vivo(root: str, request_id: str) -> dict:
    """RUST-60: the request is still launched and its worktree is the launch's (`delivery.live_entry`)."""
    return _motor("delivery.live_entry", entry=_entry(root, request_id))["entry"]


def _validar_entrega(root: str, request_id: str, commit: str, cwd: str) -> tuple[dict, str]:
    """RUST-60: request, head, clean tree and content rules are the binary's (`delivery.validate`).

    The frontier reconcile stays here until its ticket; every failure is reported at once (ENTREGAR-REVISAR).
    """
    answer = _motor("delivery.validate", entry=_entry(root, request_id), commit=commit, cwd=str(cwd),
                    casa=os.environ.get("AGENT_RELAY_DIR") or None)
    entry, sha, errores = answer["entry"], answer["sha"], list(answer.get("errors") or [])
    # FILES-SOLO-SOLAPE: off-estimate Files paths never block; the native op
    # returns them as notices and entregar only prints them for the owning PM.
    for aviso in answer.get("avisos") or []:
        print(aviso)
    try:
        _conciliar_frontera(entry["project"], entry["base"], sha, quien=entry.get("pm"))
    except ValueError as exc:
        errores.append(str(exc))
    if errores:
        raise ValueError("\n".join(errores))
    return entry, sha


def _recibo_previo(root: str, request_id: str, sha: str) -> dict | None:
    """RUST-60: the receipt already delivered for `sha` (`delivery.prior`); RECIBO-LANZADO-ENTREGA."""
    return _motor("delivery.prior", root=str(root), id=request_id, sha=sha)["prior"]


def _superseder_entregas_anteriores(root: str, entry: dict, request_id: str) -> None:
    """Único escritor de `superseded` (SUPERSEDE-AL-ENTREGAR); RUST-60: `delivery.superseded` elige."""
    import messaging.mailbox as inbox
    from messaging import store as _estado
    previos = _motor("delivery.superseded", root=str(root), entry=entry, id=request_id,
                     records=inbox.launch_records(root))["records"]
    for prev in previos:  # un dev vivo se detiene como `descartar --detener`
        if _estado.vivo(_estado.estado_recibo(root, prev)):
            from worktree import close as _cierre
            _cierre._detener(root, prev)
        _transicionar({"id": prev["id"], "inbox": root, "a": "superseded",
                       "datos": {"superseded_by": request_id}})
        with suppress(ValueError):
            _motor("recursos.superseded", root=str(root), id=prev["id"])


def completar(root: str, request_id: str, sha: str, puerta: str = "gate verde") -> dict:
    """Fase 2: revalida el HEAD y escribe el recibo bajo `launch_lock`; idempotente por SHA.

    La llama `deliver` y el worker tras el gate verde; las validaciones de contenido ya corrieron en fase 1.
    """
    import messaging.mailbox as inbox
    entry = pedido_vivo(root, request_id)
    sha = _commit(entry["project"], sha)
    with inbox.launch_lock(root):
        if git(entry["directory"], "rev-parse", "HEAD") != sha or sha == entry["base"]:
            raise ValueError("el HEAD cambió durante el gate; repite la entrega")
        git(entry["project"], "merge-base", "--is-ancestor", entry["base"], sha)
        old = _recibo_previo(root, request_id, sha)
        if old is not None:
            return old
        data = {key: entry[key] for key in ("id", "project", "branch", "base", "gestion", "directory", "session")}
        data.update(commit=sha, **({"linea": entry["linea"]} if entry.get("linea") else {}))
    # TRANSICION-UNICA: el único escritor toma el candado, relee y valida.
    campos = {k: v for k, v in data.items() if k != "id"}
    foto = json.loads(r.read_text()) if (r := receipt(root, request_id)).exists() else None  # se completa el de lanzar
    try:  # entregar emits [listo] on accept (SHA + gate state); devs never send it by hand
        ticket = entry.get("ticket") or request_id
        _avisar(root, "tecnico", "dev_worktree", f"[listo] {ticket} {sha} {puerta}",
                pm=entry.get("pm"), ticket=request_id, objeto=ticket, head=sha)
    except Exception as exc:  # a failed notice stays visible, never silent
        print(f"entregar: [listo] notice to the PM failed ({exc}); delivery not recorded", file=sys.stderr)
        raise ValueError(f"delivery without [listo] notice to the PM: {exc}") from exc
    vigente = _transicionar({"id": request_id, "inbox": root, "a": "delivered",
                               "esperado": foto, "datos": campos})
    with suppress(ValueError):
        _motor("recursos.delivered", root=str(root), id=request_id)
    _superseder_entregas_anteriores(root, entry, request_id)
    return vigente


def deliver(root: str, request_id: str, commit: str, cwd: str, *, regate: str | None = None, revisar=False) -> dict:
    import gate.queue as gate_cola
    entry, sha = _validar_entrega(root, request_id, commit, cwd)
    try:
        _tempranas.exigir(entry, sha)  # prefirma + gate_reglas, also under --revisar
    except ValueError as exc:
        if revisar or not getattr(exc, "fallos", None):
            raise
        from worktree import base_red  # ROJO-DE-BASE-TEMPRANO: la misma regla que el gate
        if (recibo := base_red.entregar_heredando(root, request_id, entry["project"], entry.get("base"), sha, exc)) is None:
            raise
        return recibo
    if revisar or (old := _recibo_previo(root, request_id, sha)) is not None:  # --revisar: no gate, no receipt
        return {"id": request_id, "sha": sha, "status": "listo-para-entregar"} if revisar else old  # reentrega idempotente: sin gate
    tree = git(entry["project"], "rev-parse", f"{sha}^{{tree}}")
    v = None if regate else _evidencia.evidencia_verde(entry["project"], tree)
    marca = not regate and _gate._verdes(entry["project"], tree)
    if v is not None or marca:
        try:
            if marca: _gate.gate(entry["project"], sha, ticket=entry.get("ticket"), etapa="entrega")  # fila `cache`
        except ValueError as exc:
            from worktree import base_red  # ENTREGA-ROJO-DE-BASE: la misma regla que el gate encolado
            if (recibo := base_red.entregar_heredando(root, request_id, entry["project"], entry.get("base"), sha, exc)) is None:
                raise ValueError(f"entrega rechazada: gate en rojo sobre {sha[:12]}; no se escribe el recibo. "
                                 f"Corrige y repite la entrega. {exc}") from exc
            return recibo
        return completar(root, request_id, sha)
    pedido = gate_cola.encolar(
        entry["project"], sha=sha, tipo="entrega", ticket=entry.get("ticket"),
        clase=clase_del_pedido(entry), quien=entry.get("pm"), etapa="entrega",
        gate_base=_gate._destino_entrega(root, entry), root=root, request_id=request_id, regate=regate)
    return {"id": request_id, "status": "gate-encolado", "sha": sha, "gate_pedido": pedido["id"],
            "siguiente": "avisa a tu PM y termina; el veredicto del gate le llega al PM"}
