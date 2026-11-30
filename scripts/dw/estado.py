#!/usr/bin/env python3
"""Un solo lector: el recibo manda desde que se encola; sin él, migración.
Los cinco lectores preguntan y traducen con `vivo`/`abierto`."""
from __future__ import annotations

import glob
import json
import os
from pathlib import Path

from . import nucleo


ESTADOS = (
    "encolado", "bloqueado", "lanzado", "en_gate", "entregado", "integrado",
    "registrado", "firmado", "mergeado", "cerrado", "sin_entrega",
    "descartado", "superseded", "excepcion",
)

# Con recibo ya entregado; vivo solo si el dev corre o su gate espera.
CON_RECIBO = frozenset({"entregado", "integrado", "registrado", "firmado",
                        "mergeado", "cerrado", "descartado", "superseded",
                        "excepcion"})
VIVOS = frozenset({"lanzado", "en_gate"})
ABIERTOS = VIVOS | frozenset({"encolado", "bloqueado"})
TERMINALES = frozenset({"cerrado", "sin_entrega", "descartado", "superseded"})
# Con PR registrada el trabajo ya salió del vuelo: la integra `mergear`.
CON_PR = frozenset({"registrado", "firmado", "mergeado"})

# `wake_nucleo` todavía expone la vida de tres valores a sus dobles históricos.
_LEGADO = frozenset({"vivo", "desconocido"})

_SUFIJOS = (".json", ".json.claim", ".json.blocked", ".json.discarded")

# Un sello por recibo (mtime y tamaño); `dw.nucleo.recibos` es el único lector.
_recibos_por_sello: dict = {}


def _recibos_de(root: str) -> dict:
    base = os.path.join(root, nucleo.LANZAR_DIR)
    sellos = []
    rutas = glob.glob(os.path.join(base, "*.delivery")) + \
        glob.glob(os.path.join(base, "archivo", "**", "*.delivery"), recursive=True)
    for ruta in sorted(rutas):
        try:
            sello = os.stat(ruta)
            sellos.append((ruta, sello.st_mtime_ns, sello.st_size))
        except OSError:
            sellos.append((ruta, 0, 0))
    clave = (os.path.realpath(root), tuple(sellos))
    if clave not in _recibos_por_sello:
        _recibos_por_sello[clave] = {pid: (datos, str(path))
                                     for pid, datos, path in nucleo.recibos(root)}
    return _recibos_por_sello[clave]


def _entrada(root: str, pedido) -> dict:
    if isinstance(pedido, dict):
        return pedido
    pid = str(pedido)
    return next((e for e in nucleo.launch_records(root) if e.get("id") == pid), {"id": pid})


def _en_cola(root: str, pid, ticket) -> str | None:
    base = os.path.join(root, nucleo.LANZAR_DIR)
    for sufijo in _SUFIJOS:
        estado = ("descartado" if sufijo.endswith(".discarded")
                  else "bloqueado" if sufijo.endswith(".blocked") else "encolado")
        for path in sorted(glob.glob(os.path.join(base, "*" + sufijo))):
            try:
                datos = json.loads(Path(path).read_text(encoding="utf-8"))
            except (OSError, ValueError):
                continue
            if not isinstance(datos, dict):
                continue
            nombre = os.path.basename(path).split(".json")[0]
            if (pid and (datos.get("id") == pid or nombre == pid)) or \
                    (not pid and ticket and datos.get("ticket") == ticket):
                return estado
    return None


def _recibo(root: str, pid, ticket, ruta=None) -> dict | None:
    if not pid and not ticket:
        return None
    objetivo = os.path.basename(str(ruta)) if ruta else None
    recibos = _recibos_de(root)
    if pid:
        found = recibos.get(pid)
        if found:
            return found[0]
        if objetivo:
            return next((datos for datos, path in recibos.values()
                         if os.path.basename(path) == objetivo), None)
        return None
    if ticket:
        return next((datos for datos, _ in recibos.values()
                     if datos.get("ticket") == ticket), None)
    return None


def _en_gate(root: str, pid, ticket, pedidos) -> bool:
    if not pid and not ticket:
        return False
    try:
        import gate_cola  # perezoso: la cola no se abre en el camino recibido
    except Exception:
        return False
    if pedidos is None:
        try:
            pedidos = gate_cola._leer(os.path.dirname(os.path.abspath(root)))
        except Exception:
            pedidos = []
    return any(p.get("tipo") == "entrega"
               and ((pid and p.get("request_id") == pid)
                    or (not pid and ticket and p.get("ticket") == ticket))
               and p.get("estado") in gate_cola.VIVOS
               for p in pedidos if isinstance(p, dict))


def _firmado(root: str, pr) -> bool:
    if pr is None:
        return False
    ruta = Path(os.path.dirname(os.path.abspath(root))) / ".sesiones" / "aprobaciones.jsonl"
    try:
        lineas = ruta.read_text(encoding="utf-8").splitlines()
    except (OSError, UnicodeError):
        return False
    for linea in lineas:
        try:
            fila = json.loads(linea)
        except ValueError:
            continue
        if isinstance(fila, dict) and fila.get("pr") == pr and fila.get("por") in ("po", "tecnica"):
            return True
    return False


def estado(root: str, pedido, *, recibo=None, puerto=None, pedidos=None,
           db_path=None, desconocidos=None) -> str:
    """Uno de `ESTADOS`. El recibo manda; `desconocidos` recibe los ids sin ver.

    Los opcionales son los dobles y la foto que ya traían los lectores.
    """
    entry = _entrada(root, pedido)
    pid, ticket, sit, sid = (entry.get("id"), entry.get("ticket"),
                             entry.get("status"), entry.get("session"))
    datos = _recibo(root, pid, ticket, recibo)
    # `lanzado` con sesión no dice si el dev sigue vivo: lo decide el puerto (abajo).
    if datos is not None and not (sid and datos.get("status") == "lanzado"):
        sit = datos.get("status")
        # MOTOR-RECIBO-UNICO: nace encolado y cubre hasta cerrado, sin sufijos.
        if sit in ("encolado", "bloqueado", "lanzado", "en_gate", "sin_entrega"):
            return sit
        if sit == "closed":
            return "cerrado"
        if sit in nucleo.SIN_ENTREGA:
            return "superseded" if sit == "superseded" else "descartado"
        if datos.get("excepcion"):
            return "excepcion"
        if datos.get("merged_at"):
            return "mergeado"
        pr = datos.get("pr")
        if _firmado(root, pr):
            return "firmado"
        if datos.get("linea_integrada"):
            return "integrado"
        return "registrado" if pr else "entregado"

    # MIGRACIÓN (borrar 2026-12-31): sin recibo, el primer `transicionar`
    # materializa el pedido en vuelo; luego esta rama se retira.
    en_cola = _en_cola(root, pid, ticket) if datos is None else None
    if en_cola:
        if en_cola == "encolado" and any(e.get("id") == pid
                                         for e in nucleo.launch_records(root)):
            return "lanzado"  # el registro de lanzamiento manda sobre el sufijo
        return en_cola

    if sit not in nucleo.FINAL and _en_gate(root, pid, ticket, pedidos):
        return "en_gate"

    if sit in nucleo.SIN_ENTREGA:
        return "superseded" if sit == "superseded" else "descartado"
    if sit == "closed":
        return "cerrado"
    if not pid:
        if desconocidos is not None:
            desconocidos.append(pid or "")
        return "lanzado"  # fail-closed para el cupo; sin id no hay observación

    if _procesado(root, sid):
        return "sin_entrega"
    try:
        if puerto is None:
            from dw.nucleo import lanzar_modulo
            _puerto = lanzar_modulo()._puerto  # perezoso: lanzar importa wake_nucleo
            puerto = _puerto(entry, root, db_path=db_path)
        corriendo = bool(puerto.activas(root, [entry]))
    except Exception:
        if desconocidos is not None:
            desconocidos.append(pid)
        return "lanzado"  # fail-closed: sin puerto no se inventa vida ni muerte
    # SESION-NACE-MUERTA: único punto de decisión. `pedido_abierto` y `estado_pedido`
    # heredan de aquí, sin preguntarle al predicado por su cuenta.
    if corriendo and nucleo.nacio_muerta(root, entry):
        return "sin_entrega"
    return "lanzado" if corriendo else "sin_entrega"


def _procesado(root: str, sid: str | None) -> bool:
    """El reap ya procesó la sesión: terminal, igual que en el lector original."""
    if not sid:
        return False
    try:
        import inbox  # perezoso: inbox importa status, que importa dw.entrega
        return sid in inbox.devs_procesados(root)
    except Exception:
        return False


def vivo(estado: str) -> bool:
    """¿El dev sigue corriendo (o su gate esperando)? Vida estricta, sin cupo."""
    return estado in VIVOS or estado in _LEGADO


def abierto(estado: str, *, retry: bool = False) -> bool:
    """¿El pedido sigue abierto? `--retry` ignora un recibo no final, como siempre."""
    if estado in TERMINALES:
        return False
    return (estado in ABIERTOS or estado in _LEGADO
            or (not retry and estado in CON_RECIBO))
