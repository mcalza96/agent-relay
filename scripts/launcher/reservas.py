#!/usr/bin/env python3
"""LANZADOR-SIN-INCIERTO: política de reservas sin sesión, en el núcleo.

El adapter de opencode solo lee (`_fallback_session_id`); decidir cuándo una
reserva vuelve a la cola es común a todo harness. Se llama desde
`try_launch_one`, que ya tiene `launch_lock`: escribir y renombrar ocurre bajo
ese candado, sin tomarlo dos veces (no es anidable).
"""
from __future__ import annotations

import glob
import json
import os
import time

import messaging.mailbox as inbox
import messaging.routing as ruteo
from core.paths import queue_dir as qdir_of
from core.pid import pid_vivo


def _nucleo():
    """El lanzador canónico, por ruta; nunca una segunda copia por nombre."""
    from worktree.state import lanzar_modulo
    return lanzar_modulo()


def _titulo(entry: dict) -> str:
    """Un título por intento: una sesión tardía no choca con la nueva."""
    base = f"dev {entry['ticket']} [{entry['id']}]"
    n = int(entry.get("intentos") or 0)
    return f"{base} #{n}" if n >= 1 else base


def _fase(entry: dict) -> str:
    return entry.get("fase") or "desconocida"


def _vencio(entry: dict, nucleo) -> bool:
    """¿Pasó el margen del CLI (o del mtime, para claims sin fase)?"""
    if entry.get("cli_desde") is not None:
        inicio = float(entry["cli_desde"])
    elif entry.get("fase") in ("reservado", "preparado"):
        return True
    else:
        try:
            inicio = os.path.getmtime(entry["_path"])
        except OSError:
            return False
    return time.time() - inicio >= nucleo._LIMITE_CLI_S


def _incierto(root: str, entry: dict, nucleo) -> None:
    """Retener el cupo con aviso único; el error marcado evita repetirlo."""
    fase = _fase(entry)
    motivo = (f"el lanzador terminó en fase {fase} sin sesión; "
              "reserva retenida, requiere reconciliación")
    if entry.get("error") == motivo:
        return
    from worktree import transition as transicion  # RUST-22: único escritor de la cola
    entry.update(status="uncertain", error=motivo)
    transicion.escribir_estado(entry["_path"], entry)
    nucleo._notify_launch_error(
        root, entry,
        f"inicio incierto en fase {fase} tras caída; reserva retenida, "
        "requiere reconciliación")


def _devolver(root: str, entry: dict, nucleo) -> None:
    """Volver a la cola bajo el candado que ya tiene el llamador."""
    fase = _fase(entry)
    intentos = int(entry.get("intentos") or 0) + 1
    from worktree import transition as transicion  # RUST-22: único escritor de la cola
    for clave in ("launcher_pid", "fase", "cli_desde"):
        entry.pop(clave, None)
    entry.update(status="pending", intentos=intentos, error=None,
                 title=_titulo(entry))
    transicion.escribir_estado(entry["_path"], entry)
    destino = entry["_path"].removesuffix(".claim")
    transicion.mover_estado(entry["_path"], destino, atomico=False)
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
        if (not seguro or
                int(entry.get("intentos") or 0) >= nucleo._REINTENTOS_INICIO or
                not _vencio(entry, nucleo)):
            _incierto(root, entry, nucleo)
        else:
            _devolver(root, entry, nucleo)
