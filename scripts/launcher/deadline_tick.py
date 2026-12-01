#!/usr/bin/env python3
"""Lectura JSON acotada del tick (FRONTERA-CERO-RECIBOS) y alias del arriendo.

El plazo duro vive en `consumidor`; aquí solo queda lo que lee el núcleo y el
adapter más los alias de la firma histórica de TICK-PLAZO, sin lógica propia.
"""
from __future__ import annotations

import json
import os

import core.consumer as consumidor
from core.paths import queue_dir  # COLA-RUTA-EN-CORE: la ruta de la cola es capa 0

# El arriendo va junto al candado de lanzamientos en la cola; el mismo path que
# deriva `consumidor.ruta_plazo` cuando el evento pasa ese candado.
TICK_PLAZO = "lanzar.plazo"


def _ruta_arriendo(root: str) -> str:
    return os.path.join(queue_dir(root), TICK_PLAZO)


def _tick_plazo_s() -> float:
    import core.thresholds as umbrales
    return umbrales.tick_plazo_s


def _tick_json_max_bytes() -> int:
    import core.thresholds as umbrales
    return umbrales.tick_json_max_bytes


def adquirir_tick(root: str, *, avisar, tomar_flock=None, ahora: float | None = None,
                  yo: int | None = None, plazo_s: float | None = None,
                  es_vivo=None, matar=None):
    """Alias fino: el arriendo lo decide `consumidor.adquirir_plazo`."""
    def aviso(motivo):
        avisar("otro tick en curso" if motivo == "ocupado" else motivo)

    return consumidor.adquirir_plazo(
        "lanzar", root, avisar=aviso, tomar_flock=tomar_flock, ahora=ahora, yo=yo,
        plazo_s=_tick_plazo_s() if plazo_s is None else plazo_s,
        es_vivo=consumidor.pid_vivo if es_vivo is None else es_vivo,
        matar=consumidor._matar if matar is None else matar,
        plazo_ruta=_ruta_arriendo(root))


def borrar_arriendo(root: str, yo: int, fin: float) -> None:
    consumidor.borrar_plazo("lanzar", root, yo, fin, plazo_ruta=_ruta_arriendo(root))


def renovar_arriendo(root: str, arriendo: list, *, yo: int | None = None,
                     ahora: float | None = None, plazo_s: float | None = None) -> float | None:
    """TICK-RENUEVA-PLAZO: renueva el arriendo propio y deja el fin vigente en `arriendo[0]`.

    El tick lo llama antes de cada lanzamiento: el cálculo previo y los
    lanzamientos anteriores no se comen el plazo del siguiente. Un paso
    colgado no renueva y el próximo tick lo releva. Tras un relevo no pisa.
    """
    nuevo = consumidor.renovar_plazo(
        "lanzar", root, os.getpid() if yo is None else yo, arriendo[0], ahora=ahora,
        plazo_s=_tick_plazo_s() if plazo_s is None else plazo_s,
        plazo_ruta=_ruta_arriendo(root))
    if nuevo is not None:
        arriendo[0] = nuevo
    return nuevo


def _json_acotado(texto):
    """Parsea JSON solo si el texto cabe en el tope; si no, None sin parsear."""
    if not isinstance(texto, (str, bytes)) or len(texto) > _tick_json_max_bytes():
        return None
    try:
        return json.loads(texto)
    except (ValueError, TypeError):
        return None


def _leer_log_acotado(path: str) -> list[dict]:
    """Últimas entradas del log, leyendo como máximo la cola de `tope` bytes.

    Solo importan las sesiones recientes (el centinela de avisos deduplica por
    sid), así que recortar por la cola no pierde nada operativo y sí acota el
    bucle de `json.loads` que alimentaba el incidente. La primera línea del
    trozo puede venir partida: se descarta; una línea mayor que el tope se
    salta entera, no se parsea.
    """
    tope = _tick_json_max_bytes()
    try:
        with open(path, "rb") as f:
            f.seek(0, os.SEEK_END)
            tam = f.tell()
            f.seek(max(0, tam - tope))
            crudo = f.read()
    except OSError:
        return []
    lineas = crudo.splitlines()
    if tam > tope and lineas:
        lineas = lineas[1:]
    out = []
    for linea in lineas:
        if not linea.strip() or len(linea) > tope:
            continue
        datos = _json_acotado(linea)
        if isinstance(datos, dict):
            out.append(datos)
    return out
