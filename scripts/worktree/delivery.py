"""Entrega de un pedido (prepare/deliver) y validación de su base."""
from __future__ import annotations

from contextlib import contextmanager, suppress
from pathlib import Path
import fcntl
import json
import os
import sys
import threading
from gate import runner as _gate
from worktree import evidence as _evidencia
from worktree import early_rules as _tempranas
from worktree.pr_boundary import _conciliar_frontera
from worktree.state import _commit, _entry, clase_del_pedido, git, receipt
from core.records import launch_records
from core.records import vivo as _vivo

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


# Cola: el mismo candado de la cola que usaba el store retirado (mismo archivo
# `core.paths.queue_dir(root)/QUEUE_LOCK`, flock exclusivo, sin anidar en el hilo),
# para excluirse con los escritores que aún pasan por `store` (p. ej. `gate/queue_exec`).
_hilo_candado = threading.local()


@contextmanager
def _candado_cola(root: str):
    if getattr(_hilo_candado, "activo", False):
        raise ValueError("launch_lock already taken in this thread: it does not nest")
    from core import paths as _rutas
    candado = os.path.join(_rutas.queue_dir(str(root)), _rutas.QUEUE_LOCK)
    os.makedirs(os.path.dirname(candado), exist_ok=True)
    with open(candado, "a+") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        _hilo_candado.activo = True
        try:
            yield
        finally:
            _hilo_candado.activo = False


# Sufijos que `store._cuerpo_recibo` mandaba en el puente (mismo orden).
_SUFIJOS_RECIBO = (".json.discarded", ".json.blocked", ".claim", ".json", ".delivery")


def _proyectar_recibo(root: str, pid: str, a: str | None = None, **datos) -> dict:
    """Compat local del `proyectar_recibo` de la cola para entregar.

    Mismo candado, misma foto CAS (`_esperado`), mismo cuerpo (`id`, `datos` sin
    claves `_`, `inbox`, `actor`, `origen`) y mismo `request transition`. Los
    chequeos de tabla (terminales, movibles, `closed`, `en_gate`) ya no se
    duplican aquí: los posee el puente (`relay-log::proyectar_recibo`).
    """
    cambio = datos.pop("_cambio", "el recibo cambió durante la transición; reintenta")
    esperado = datos.pop("_esperado", None)
    if "status" in datos:
        raise ValueError("proyectar_recibo: the state goes in `a`, not in the data")
    with _candado_cola(root):
        ruta = str(receipt(root, pid))
        try:
            with open(ruta, encoding="utf-8") as f:
                vigente = json.load(f)
        except OSError:
            vigente = {}
        if not isinstance(vigente, dict):
            vigente = {}
        if esperado is not None and vigente != esperado:
            raise ValueError(cambio)
        vigente.setdefault("id", pid)
        if a is not None:
            vigente["status"] = a
        vigente.update(datos)
        nombre = os.path.basename(ruta)
        carga = {k: v for k, v in vigente.items() if not k.startswith("_")}
        carga["id"] = nombre.split(".json")[0].split(".delivery")[0]
        carga["_sufijo"] = next((s for s in _SUFIJOS_RECIBO if ruta.endswith(s)), "")
        carga["_ruta"] = ruta
        cuerpo = {"id": pid, "datos": carga, "inbox": str(root),
                  "actor": vigente.get("por") or vigente.get("actor") or "relay-py",
                  "origen": "worktree.delivery"}
        try:
            from core import rust_puente
            return rust_puente.llamar("request transition", cuerpo)
        except RuntimeError as exc:
            raise ValueError(f"projection of {pid} failed: {exc}") from exc


def _estado_pedido(root: str, entry: dict) -> str:
    """Vida de un pedido (`motor vida.estado`); la decide el puente.

    Si la decisión llega al puerto (`harness: true`), fail-closed a `lanzado`:
    sin puerto no se inventa vida ni muerte (igual que `store` sin puerto).
    """
    respuesta = _motor("vida.estado", root=str(root), entry=entry)
    if respuesta.get("harness"):
        return "lanzado"
    return respuesta["estado"]


def _aviso_listo(root: str, entry: dict, request_id: str, sha: str, puerta: str) -> None:
    """BLOQUEADOR RUST-93B2-HUBS: `ruteo.enviar` no tiene op de puente.

    `relay-avisos::envio::enviar` ya existe en Rust, pero `relay notice`
    (`crates/relay-cli/src/cmd/notice.rs`: solo ops `ruteo.tabla/validar/modo/
    despierta/clase_de`, `autorizacion.*`, `identidad.*`, `dueno.*`, `resuelto.*`)
    y `relay-engine/src/puente.rs` no exponen ningún `enviar`. Haría falta una op
    nueva (p. ej. `ruteo.enviar`) que reciba `{clase, remitente, texto, ticket, pr,
    pm, objeto, head, hecho}` y replique `routing.enviar`: modo consultable →
    JSONL, destinos por clase, repliegue al asistente, dedup `(clase, objeto,
    head, buzón)`, ventana de hechos, marcado `{clase:…}` e `inbox send` por
    buzón. NO reimplementarlo en Python (espejo prohibido): entregar sin el
    `[listo]` al PM sigue siendo error, como antes. Al exponer la op, este helper
    llama al puente y el flujo de abajo vuelve a correr.
    """
    _ = root
    ticket = entry.get("ticket") or request_id
    motivo = (f"sin op de puente para ruteo.enviar (clase=tecnico, remitente=dev_worktree, "
              f"pm={entry.get('pm')}, ticket={ticket}, objeto={ticket}, head={sha}): "
              f"[listo] {ticket} {sha} {puerta}")
    print(f"entregar: [listo] notice to the PM failed ({motivo}); delivery not recorded",
          file=sys.stderr)
    raise ValueError(f"delivery without [listo] notice to the PM: {motivo}")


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
    previos = _motor("delivery.superseded", root=str(root), entry=entry, id=request_id,
                     records=launch_records(root))["records"]
    for prev in previos:  # un dev vivo se detiene como `descartar --detener`
        if _vivo(_estado_pedido(root, prev)):
            from worktree import close as _cierre
            _cierre._detener(root, prev)
        _proyectar_recibo(root, prev["id"], "superseded", superseded_by=request_id)
        with suppress(ValueError):
            _motor("recursos.superseded", root=str(root), id=prev["id"])


def completar(root: str, request_id: str, sha: str, puerta: str = "gate verde") -> dict:
    """Fase 2: revalida el HEAD y escribe el recibo bajo `launch_lock`; idempotente por SHA.

    La llama `deliver` y el worker tras el gate verde; las validaciones de contenido ya corrieron en fase 1.
    """
    entry = pedido_vivo(root, request_id)
    sha = _commit(entry["project"], sha)
    with _candado_cola(root):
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
    # entregar emite [listo] al aceptar (SHA + estado del gate); ningún dev lo manda a mano
    _aviso_listo(root, entry, request_id, sha, puerta)
    vigente = _proyectar_recibo(root, request_id, "delivered", _esperado=foto, **campos)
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
