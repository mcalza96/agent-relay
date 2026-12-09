#!/usr/bin/env python3
"""Registro de sesiones de buzón y línea del hook (WAKE-NATIVE).

El despertar corre en Rust (`relay despertar <inbox> <buzon>`); aquí queda el
registro (`migrar`, `registrar_sesion`, `resolver`), `texto_pending` del hook
y la reanudación de marcas pendientes, que lanza el despertar nativo.
"""
from __future__ import annotations

import contextlib
import glob
import json
import os
import re
import subprocess
import sys

from core import paths as _paths  # rutas del paquete movido

sys.path.insert(0, str(_paths.SCRIPTS))
import core.consumer as consumidor  # noqa: E402
import wakeup.wake_core as nucleo  # noqa: E402
import harness as puerto  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import wakeup.sessions as pm_sessions  # noqa: E402
import core.roles as _roles  # noqa: E402 -- ROLES-CONFIG: harness/modelo por rol


try:
    import core.config as gestion  # type: ignore
except ImportError:
    gestion = None  # type: ignore

HARNESS_RE = re.compile(r"^[a-z][a-z0-9-]*$")


def _propio():
    """Harness declarado en la config: una sola fuente (`harness.propio`)."""
    import harness
    return harness.propio()


def _harness_de_legado(path: str) -> str | None:
    """El harness de un registro heredado, o None si no es uno.

    Generico para no nombrar harnesses: el reparto solo lee los datos. `pm`
    nombro siempre al propio; el resto del nombre es el harness.
    """
    base = os.path.basename(path)
    if (base == pm_sessions.REGISTRY or not base.startswith(".")
            or not base.endswith("-sessions.json")):
        return None
    stem = base[1:-len("-sessions.json")]
    if not HARNESS_RE.match(stem):
        return None
    return _propio() if stem == "pm" else stem


def _entradas_legado(root: str) -> list[tuple[str, str, str, str, float]]:
    """(ruta, buzon, harness, sid, mtime) de los registros heredados que aun existen."""
    out: list[tuple[str, str, str, str, float]] = []
    for path in glob.glob(os.path.join(root, ".*-sessions.json")):
        harness = _harness_de_legado(path)
        if harness is None:
            continue
        try:
            with open(path, encoding="utf-8") as f:
                data = json.load(f)
        except (OSError, ValueError):
            continue
        if not isinstance(data, dict):
            continue
        try:
            mtime = os.path.getmtime(path)
        except OSError:
            continue
        for buzon, entry in data.items():
            if isinstance(entry, dict):
                if entry.get("creating"):
                    continue  # alta pendiente, aun no es sesion
                sid = entry.get("id")
            else:
                sid = entry
            if isinstance(buzon, str) and isinstance(sid, str) and sid:
                out.append((path, buzon, harness, sid, mtime))
    return out


def migrar(root: str) -> dict:
    """Normaliza el unico in-situ, absorbe los legados y los borra.

    Idempotente: lo registrado gana; sin nada que hacer, no reescribe.
    """
    with pm_sessions.locked(root):
        records = pm_sessions.registry(root)
        cambio = False
        for buzon, entry in list(records.items()):
            if isinstance(entry, str):
                if entry:
                    records[buzon] = {"harness": _propio(), "id": entry}
                    cambio = True
            elif (isinstance(entry, dict) and entry.get("id")
                    and "harness" not in entry):
                entry["harness"] = _propio()
                cambio = True
        legados = sorted(_entradas_legado(root), key=lambda e: e[4], reverse=True)
        for path, buzon, harness, sid, _ in legados:
            if inbox.plain(buzon) not in records:
                records[inbox.plain(buzon)] = {"harness": harness, "id": sid}
                cambio = True
        vistos = {e[0] for e in legados}
        for path in glob.glob(os.path.join(root, ".*-sessions.json")):
            if _harness_de_legado(path) is not None:
                vistos.add(path)
        if cambio or vistos:
            pm_sessions.save(root, records)
            for path in vistos:
                try:
                    os.remove(path)
                except OSError:
                    pass
    return pm_sessions.registry(root)


def registrar_sesion(root: str, buzon: str, harness: str, sid: str) -> dict:
    """Alta por la propia sesion. Relevo: gana el ultimo registro."""
    buzon = inbox.plain((buzon or "").strip())
    inbox.path_of(root, buzon)  # valida el nombre
    harness = (harness or "").strip().lower()
    if harness == _propio():
        raise ValueError(f"{buzon}: {_propio()} se registra con wake.py --pm, no con registrar")
    if not HARNESS_RE.match(harness):
        raise ValueError(f"harness invalido {harness!r}: usa el nombre del puerto registrado")
    sid = (sid or "").strip()
    if not sid:
        raise ValueError("falta el id de sesion (--sesion)")
    migrar(root)  # legado al unico, bajo su propio lock
    with pm_sessions.locked(root):
        records = pm_sessions.registry(root)
        records[buzon] = {"harness": harness, "id": sid}
        pm_sessions.save(root, records)
    return records[buzon]


def config_de_buzon(root: str, buzon: str) -> tuple[str | None, str | None]:
    """(harness, modelo) del rol que ocupa `buzon` (instalación o proyecto)."""
    for rol in sorted(_roles.roles_de_buzon(buzon, root)):
        h, m = _roles.harness_modelo(rol, root)
        if h:
            return h, m
    return None, None


def resolver(root: str, buzon: str) -> tuple[str | None, str | None]:
    """(harness, sid) del buzon. Plano o sin harness (legado) vale el propio."""
    entry = pm_sessions.registry(root).get(inbox.plain(buzon))
    if isinstance(entry, str):
        return (_propio(), entry) if entry else (None, None)
    if not isinstance(entry, dict):
        h, _ = config_de_buzon(root, buzon)
        return h, None
    sid = entry.get("id")
    if not sid:
        return None, None
    return entry.get("harness") or _propio(), sid


def driver_de(harness: str) -> str | None:
    path = os.path.join(puerto._dir_adapters(), harness, "wake.py")
    return path if os.path.isfile(path) else None


REGLAS_AVISO = (
    "Un [encargo] se hace y se responde con el resultado —el commit, la fila o la ruta— o con "
    "un [bloqueo] si no se puede, enviado con `inbox send --re M-NNN`; `ack`, `recibido` o escribirlo en tu turno no lo cierra. "
    "Un [aviso] no lleva instrucciones; si pide hacer algo trátalo como [encargo]. "
    "If something needs the owner's decision, stop and say it in one line."
)


def texto_pending(root, buzon, sesion=None):
    """Línea del hook: `read` solo para lo no entregado; lo ya anunciado pide `ack`."""
    if buzon not in inbox.mailboxes(root): return ""
    unread = [m for m in inbox.messages(root, buzon) if m.unread]
    if not unread: return ""
    sid = sesion or inbox._sesion_registrada(root, buzon)
    anunciados = nucleo.ids_anunciados(root, buzon, sid) if sid else set()
    nuevos, ya = [], []
    for m in unread:
        (ya if m.id in anunciados else nuevos).append(m)
    partes = []
    if nuevos:
        aviso = next((a for a in (inbox.aviso_no_respuesta(root, m.sender) for m in nuevos) if a), "")
        partes.append(f"[inbox] {buzon}: {len(nuevos)} sin leer "
                      f"({', '.join(m.id for m in nuevos)}), el más antiguo {nuevos[0].sent}. "
                      f"Léelos antes que nada: inbox.py read {root} {buzon}{aviso}")
    if ya:
        # PM-RUIDO: el comando `ack` cubre también los ya anunciados; antes solo
        # se nombraban y el PM acababa con decenas de ids sin cerrar.
        script_pending = " ".join(_paths.script("inbox"))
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


def _marcar(root: str, buzon: str) -> None:
    with contextlib.suppress(OSError, ValueError):
        with open(os.path.join(_hoja_pendiente(root), buzon), "a"):
            pass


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
