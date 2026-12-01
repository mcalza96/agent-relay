"""Un hecho en curso calla el recordatorio, con ligazón estructurada (AVISOS-SOLO-CON-ACCION).

`hecho_en_curso(referencia, desde, *, root)` es la única consulta: devuelve la
evidencia de que alguien ya tomó el hecho (un `[encargo]` posterior ligado a la
misma clave, o una devolución vigente con el PM vivo), o None. Ante cualquier
duda devuelve None: el aviso se envía, nunca se calla por una lectura rota.

Solo importa `messaging.store`, `core.records` y `umbrales`; `wake_core` se abre
en diferido. Los recibos se leen aquí (capa 0), no desde `resuelto.py`.
"""
from __future__ import annotations

import datetime
import json
import re
import time
from pathlib import Path

import core.thresholds as umbrales
from core import records
from messaging import store

# Ligazón estructurada: un número de PR suelto o un ticket en prosa NO alcanza.
_PR_SHA = re.compile(r"\[pr:(?P<repo>[^\]#]+)#(?P<num>\d+)@(?P<sha>[0-9a-fA-F]{7,40})\]")
_PR_CORTA = re.compile(r"\b(?P<repo>[A-Za-z0-9_.-]+)#(?P<num>\d+)\b")
_ENCARGO = re.compile(r"^\[encargo\](?:\s|$)", re.IGNORECASE)


def _fecha(sello) -> float | None:
    """Epoch del sello del buzón; None si no se lee (fail-open)."""
    try:
        return datetime.datetime.strptime(sello.strip(), store.FMT).timestamp()
    except (AttributeError, ValueError):
        return None


def _clave(referencia: str) -> tuple[str | None, int | None, str | None]:
    """(repo, número, head) solo de una referencia estructurada."""
    if m := _PR_SHA.search(referencia or ""):
        return m.group("repo"), int(m.group("num")), m.group("sha")
    if m := _PR_CORTA.search(referencia or ""):
        return m.group("repo"), int(m.group("num")), None
    return None, None, None


def _hechos(root: str) -> list[dict]:
    try:
        lineas = Path(root, ".hechos.jsonl").read_text(encoding="utf-8").splitlines()
    except OSError:
        return []
    out = []
    for linea in lineas:
        try:
            fila = json.loads(linea)
        except ValueError:
            continue
        if isinstance(fila, dict):
            out.append(fila)
    return out


def hecho_en_curso(referencia, desde, *, root) -> str | None:
    """Evidencia de que el hecho está en curso, o None (se avisa).

    `desde` es el sello del recordatorio: solo cuenta un `[encargo]` posterior.
    Sin fecha, sin referencia estructurada o con una lectura rota, None.
    """
    if not referencia or desde is None:
        return None
    try:
        inicio = _fecha(desde)
        if inicio is None:
            return None
        repo, num, sha = _clave(referencia)
        if repo is None:
            return None
        objeto = f"{repo}#{num}"
        posteriores = []
        for buzon in store.mailboxes(root):
            for mensaje in store.messages(root, buzon):
                if not _ENCARGO.match(mensaje.text or ""):
                    continue
                if mensaje.sender in store.SISTEMA:
                    continue
                when = _fecha(mensaje.sent)
                if when is not None and when > inicio:
                    posteriores.append((buzon, mensaje))

        # (a) la clave (hecho, objeto, head) del índice apunta a ese [encargo].
        mids = {(f.get("mid"), f.get("buzon")) for f in _hechos(root)
                if f.get("hecho") and f.get("objeto") == objeto and f.get("head") == sha}
        for buzon, mensaje in posteriores:
            if (mensaje.id, buzon) in mids:
                return f"encargo en curso {buzon} {mensaje.id} para {objeto}@{sha}"

        # (b) el propio [encargo] lleva la etiqueta [pr:repo#N@sha] del head.
        if sha:
            for buzon, mensaje in posteriores:
                m = _PR_SHA.search(mensaje.text)
                if (m and m.group("repo") == repo and int(m.group("num")) == num
                        and m.group("sha") == sha):
                    return f"encargo en curso {buzon} {mensaje.id} con [pr:{objeto}@{sha}]"

        # Devolución vigente: solo calla si el PM del recibo está vivo.
        from wakeup import wake_core  # diferido: permitido por capas

        vivo_min = float(umbrales.leer(root).get("pm_vivo_min", 10))
        ahora = time.time()
        for pid, datos, _path in records.recibos(root):
            if datos.get("pr_head") != sha and datos.get("commit") != sha:
                continue
            if not records.deriva_returned(datos, False):
                continue
            pm = datos.get("pm")
            despertar = wake_core.ultimo_despertar(root, pm)
            if despertar is not None and ahora - despertar < vivo_min * 60:
                return f"devolución vigente {pid} de {pm} en {objeto}@{sha}"
    except Exception:
        return None  # fail-open: ante duda se avisa
    return None
