#!/usr/bin/env python3
"""LANZADOR-SIN-INCIERTO: reservation policy without a session, in the core.

RUST-51 bridge: the queue reads and writes stay here (effects, under the
caller's `launch_lock`), every rule lives in `relay motor` (`reserva.*`
ops). Same API.
"""
from __future__ import annotations

import glob
import json
import os
import time

import messaging.mailbox as inbox
import messaging.routing as ruteo
from core.paths import queue_dir as qdir_of
from core import rust_puente as _puente
from core.pid import pid_vivo


def _motor(op: str, **carga):
    """Reservation decisions live in `relay motor`; effects stay here."""
    return _puente.llamar("motor", {"op": op, **carga})


def _nucleo():
    """The canonical launcher, by path; never a second copy by name."""
    from worktree.state import lanzar_modulo
    return lanzar_modulo()


def _titulo(entry: dict) -> str:
    """One title per attempt: a late session never clashes with the new one."""
    return _motor("reserva.titulo", ticket=entry["ticket"], id=entry["id"],
                  intentos=entry.get("intentos") or 0)["titulo"]


def _fase(entry: dict) -> str:
    return entry.get("fase") or "desconocida"


def _vencio(entry: dict, nucleo) -> bool:
    """Past the CLI margin (or the mtime, for phaseless claims)?"""
    try:
        mtime = os.path.getmtime(entry["_path"])
    except OSError:
        mtime = None
    return bool(_motor("reserva.vencida", cli_desde=entry.get("cli_desde"),
                       fase=entry.get("fase"), mtime=mtime, ahora=time.time(),
                       limite=nucleo._LIMITE_CLI_S)["vencida"])


def _incierto(root: str, entry: dict, nucleo) -> None:
    """Hold the quota with a single notice; the marked error avoids repeats."""
    motivo = _motor("reserva.motivo_incierto", fase=_fase(entry))["motivo"]
    if entry.get("error") == motivo:
        return
    from messaging import store as tienda  # RUST-25: único escritor de la cola
    entry.update(status="uncertain", error=motivo)
    tienda.escribir_estado(entry["_path"], entry)
    nucleo._notify_launch_error(
        root, entry,
        f"inicio incierto en fase {_fase(entry)} tras caída; reserva retenida, "
        "requiere reconciliación")


def _devolver(root: str, entry: dict, nucleo) -> None:
    """Back to the queue under the lock the caller already holds."""
    fase = _fase(entry)
    intentos = int(entry.get("intentos") or 0) + 1
    from messaging import store as tienda  # RUST-25: único escritor de la cola
    for clave in ("launcher_pid", "fase", "cli_desde"):
        entry.pop(clave, None)
    entry.update(status="pending", intentos=intentos, error=None,
                 title=_titulo(entry))
    tienda.escribir_estado(entry["_path"], entry)
    destino = entry["_path"].removesuffix(".claim")
    tienda.mover_estado(entry["_path"], destino, atomico=False)
    entry["_path"] = destino
    ruteo.enviar(
        root, "resultado", "lanzador",
        f"[aviso] {entry.get('ticket')}: el lanzador murió en fase {fase} sin sesión; "
        f"el pedido vuelve a la cola (intento {intentos})",
        pm=entry.get("pm"), ticket=entry.get("ticket"))


def _reconciliar_reservas(root: str, db_path: str | None = None) -> None:
    nucleo = _nucleo()
    records = {e.get("id"): e for e in inbox.launch_records(root)}
    for path in glob.glob(os.path.join(qdir_of(root), "*.json.claim")):
        with open(path, encoding="utf-8") as f:
            entry = json.load(f)
        entry["_path"] = path
        prior = records.get(entry.get("id"))
        seguro = True
        try:
            if prior and prior.get("session"):
                sid = prior["session"]
            else:
                puerto = nucleo._puerto_lecturas(root, entry, db_path)
                leer = getattr(puerto, "_fallback_session_id", None)
                seguro = leer is not None
                sid = leer(db_path, entry) if seguro else None
        except Exception:
            sid, seguro = None, False
        if isinstance(sid, str) and sid:
            nucleo._record_session_locked(root, entry, sid)
            continue
        if not (entry.get("launcher_pid") and
                entry.get("status") in ("launching", "uncertain") and
                not pid_vivo(entry["launcher_pid"])):
            continue
        accion = _motor("reserva.accion", seguro=seguro,
                        intentos=entry.get("intentos") or 0,
                        maximos=nucleo._REINTENTOS_INICIO,
                        vencida=_vencio(entry, nucleo))["accion"]
        if accion == "devolver":
            _devolver(root, entry, nucleo)
        else:
            _incierto(root, entry, nucleo)
