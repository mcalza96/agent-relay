#!/usr/bin/env python3
"""Registro de sesiones de buzón y línea del hook (WAKE-NATIVE).

PUENTE RUST-55: el registro (`migrar`, `registrar_sesion`, `resolver`)
vive en el binario (`relay sesiones`, `relay-harness::sesiones`); aquí queda
la misma API y cada decisión sale del `relay` por `core/rust_puente.py`.
El despertar (`despertar`), la línea del hook (`texto_pending`) y la
reanudación de marcas pendientes siguen en Python: cuándo despertar lo
decide la regla `despertar` del motor, no este ticket.
"""
from __future__ import annotations

import contextlib
import json
import os
import subprocess
import sys

from core import paths as _paths  # rutas del paquete movido

sys.path.insert(0, str(_paths.SCRIPTS))
import core.consumer as consumidor  # noqa: E402
import wakeup.wake_core as nucleo  # noqa: E402
import harness as puerto  # noqa: E402
import wakeup.sessions as pm_sessions  # noqa: E402
from core import rust_puente as _puente  # noqa: E402
from core.receipt_contract import plano as _plano, inbox_messages, inbox_mailboxes  # noqa: E402


try:
    import core.config as gestion  # type: ignore
except ImportError:
    gestion = None  # type: ignore


def _propio():
    """Harness declarado en la config: una sola fuente (`harness.propio`)."""
    import harness
    return harness.propio()


def _llamar(operacion: str, carga: dict):
    respuesta = _puente.llamar(f"sesiones {operacion}", carga)
    if isinstance(respuesta, dict) and "error" in respuesta:
        raise ValueError(respuesta["error"])
    return respuesta


def migrar(root: str) -> dict:
    """Normaliza el unico in-situ, absorbe los legados y los borra.

    Idempotente: lo registrado gana; sin nada que hacer, no reescribe.
    La decisión vive en el binario; el candado sigue aquí.
    """
    with pm_sessions.locked(root):
        return _llamar("migrate", {"op": "migrate", "root": root,
                                   "own": _propio()})["records"]


def registrar_sesion(root: str, buzon: str, harness: str, sid: str) -> dict:
    """Alta por la propia sesion. Relevo: gana el ultimo registro."""
    import re as _re
    buzon = _plano((buzon or "").strip())
    if not _re.match(r"^[A-Za-z0-9][A-Za-z0-9._-]*$", buzon):
        raise ValueError(f"bad mailbox name {buzon!r}")
    harness = (harness or "").strip().lower()
    if harness == _propio():
        raise ValueError(f"{buzon}: {_propio()} se registra con relay wake --pm, no con registrar")
    migrar(root)  # legado al unico, bajo su propio lock
    with pm_sessions.locked(root):
        return _llamar("register", {"op": "register", "root": root, "buzon": buzon,
                                    "harness": harness, "sid": (sid or "").strip(),
                                    "own": _propio(),
                                    "at": __import__("datetime").datetime.now().astimezone().isoformat()})["entry"]


def resolver(root: str, buzon: str) -> tuple[str | None, str | None]:
    """(harness, sid) del buzon. Plano o sin harness (legado) vale el propio."""
    respuesta = _llamar("resolve", {"op": "resolve", "root": root,
                                    "buzon": _plano(buzon), "own": _propio()})
    if "missing" in respuesta:
        return nucleo.ficha(buzon, root)["harness"], None
    if "blank" in respuesta:
        return None, None
    return respuesta.get("harness"), respuesta.get("sid")


def _sesion_registrada(root: str, pm: str) -> str | None:
    """Id de sesión del buzón en el registro, o None (RUST-93B2-HUBS: sin inbox)."""
    from core.records import sesiones
    try:
        entrada = sesiones(root).get(pm)
    except Exception:
        return None
    if isinstance(entrada, str):
        return entrada or None
    if isinstance(entrada, dict) and not entrada.get("creating"):
        return entrada.get("id") or None
    return None


def _aviso_no_respuesta(root: str, sender: str) -> str:
    """Sufijo de los mensajes de sistema; el PO se resuelve al leer (nativo)."""
    _SISTEMA = {"check", "wake", "barrido", "lanzador", "registrar-pr",
                "vigilante", "vigia", "gate-cola", "mergear", "aprobar",
                "dev_worktree", "pr-watch", "motor", "main-rojo",
                "relay", "lanzables"}
    return (f" (sistema: no se responde; consultas a {nucleo.po(root)})"
            if sender in _SISTEMA else "")


def texto_pending(root, buzon, sesion=None):
    """Línea del hook: `read` solo para lo no entregado; lo ya anunciado pide `ack`."""
    if buzon not in inbox_mailboxes(root): return ""
    unread = [m for m in inbox_messages(root, buzon) if m.unread]
    if not unread: return ""
    sid = sesion or _sesion_registrada(root, buzon)
    anunciados = nucleo.ids_anunciados(root, buzon, sid) if sid else set()
    nuevos, ya = [], []
    for m in unread:
        (ya if m.id in anunciados else nuevos).append(m)
    partes = []
    if nuevos:
        aviso = next((a for a in (_aviso_no_respuesta(root, m.sender) for m in nuevos) if a), "")
        partes.append(f"[inbox] {buzon}: {len(nuevos)} sin leer "
                      f"({', '.join(m.id for m in nuevos)}), el más antiguo {nuevos[0].sent}. "
                      f"Léelos antes que nada: inbox.py read {root} {buzon}{aviso}")
    if ya:
        # PM-RUIDO: el comando `ack` cubre también los ya anunciados; antes solo
        # se nombraban y el PM acababa con decenas de ids sin cerrar.
        script_pending = " ".join([str(_paths.ruta_vieja("relay")), "inbox"])
        partes.append(f"[inbox] {buzon}: ya en tu historial: "
                      f"{', '.join(m.id for m in ya)}; tras actuar: "
                      f"`python3 {script_pending} ack {root} {buzon} "
                      f"{' '.join(m.id for m in ya)}`")
    return "\n".join(partes)


def raiz_buzon(arg: str) -> str:
    """Alias de la primitiva: una sola regla para decidir qué es un buzón."""
    if gestion is None:
        raise ValueError(f"sin gestión para resolver el buzón {arg}")
    return gestion.buzon(arg)


def despertar(root: str, buzon: str) -> str:
    """Un despertar, en el binario: devuelve su línea de decisión."""
    argv = consumidor.invoca_consumidor("despertar", root, buzon)
    if argv is None:
        return "skipped: sin relay instalado"
    r = subprocess.run(argv, capture_output=True, text=True, check=False)
    return (r.stdout or "").strip().splitlines()[-1:][0] if (r.stdout or "").strip() else ""



def _dir_pendiente(root: str) -> str:
    return os.path.join(root, ".consumidores", "despertar-pendiente")


def _hoja_pendiente(root: str) -> str:
    """Solo hojas, nunca la raíz: la ruta pasa primero por la primitiva."""
    import core.consumer as consumidor
    base = _dir_pendiente(raiz_buzon(root))
    consumidor._crear_hoja(os.path.dirname(base))
    consumidor._crear_hoja(base)
    return base


def _desmarcar(root: str, buzon: str) -> None:
    with contextlib.suppress(OSError, ValueError):
        os.unlink(os.path.join(_dir_pendiente(raiz_buzon(root)), buzon))


@contextlib.contextmanager
def _en_curso(root: str, buzon: str):
    """Flock NB por buzón mientras dura todo el reintento; rinde None si ya hay uno."""
    import core.consumer as consumidor
    try:
        base = _hoja_pendiente(root)
    except ValueError:
        yield None
        return
    f = consumidor.try_flock(os.path.join(base, f"{buzon}.en-curso"))
    try:
        yield None if f is None else os.getpid()
    finally:
        if f is not None:
            f.close()


def retomar_pendientes(root: str) -> list[str]:
    """DESPERTAR-PENDIENTE: dispara el despertar de cada buzón con marca y la
    borra al arrancarlo; con un despertar en curso la deja. Devuelve los
    buzones retomados. Sin reloj: lo llama el siguiente evento."""
    import core.projects as proyectos
    try:
        marcas = sorted(n for n in os.listdir(_dir_pendiente(raiz_buzon(root)))
                        if not n.endswith(".en-curso"))
    except (OSError, ValueError):
        return []
    retomados = []
    for buzon in marcas:
        with _en_curso(root, buzon) as libre:
            if libre is None:
                continue
        proyectos.suelto("despertar", root, buzon)
        _desmarcar(root, buzon)
        retomados.append(buzon)
    return retomados


# CORTE-CAPAS-CORE: invertimos la arista. El despertar se inscribe al cargar;
# `core.consumer.asegurar` solo corre los ganchos best-effort inscritos.
consumidor.al_asegurar(retomar_pendientes)
