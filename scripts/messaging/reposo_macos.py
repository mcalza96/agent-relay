"""macOS sleep source (RUST-50 bridge): parsing in `relay motor`.

Outside the core stay the format glue and the process: `subprocess` and
`time` remain module attributes (tests double them), the memo and the cache
path stay here, and only the log parsing and the window trim delegate.
"""
from __future__ import annotations

import json
import os
import subprocess
import time

from messaging.store import REPOSO_CACHE_S  # espejo de relay-avisos::messaging

from core import reposo
from core import rust_puente as _puente

_CACHE_NOMBRE = "reposo.json"

_MEMO = None  # None = pasada sin leer; instalar() lo reinicia
_RUTA_CACHE = None  # <gestion>/.sesiones/reposo.json; la fija instalar()


def intervalos_de_log(texto: str) -> list[tuple[float, float]]:
    """Pares epoch sleep→despertar de un log fijo de `pmset -g log`."""
    return [tuple(par) for par in _puente.llamar(
        "motor", {"op": "reposo.parse", "texto": texto})["pares"]]


def _waketime():
    """Segundo del último despertar según `sysctl`; None si no se puede leer."""
    try:
        salida = subprocess.run(
            ["sysctl", "-n", "kern.waketime"], stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL, text=True, check=False, timeout=30)
        if salida.returncode != 0:
            return None
        texto = salida.stdout or ""
        inicio = next((i for i in range(len(texto) - 2)
                       if texto[i:i + 3] == "sec"
                       and (i == 0 or not (texto[i - 1].isalnum() or texto[i - 1] == "_"))),
                      None)
        if inicio is None:
            return None
        tras_igual = texto[inicio + 3:].partition("=")[2]
        numero = "".join(
            ch for ch in tras_igual.lstrip(" \t")[:64].split(",")[0].split("}")[0]
            if ch.isdigit())
        return numero or None
    except Exception:
        return None


def _leer_pmset():
    """Una lectura del registro del sistema; cualquier fallo es 'sin reposo'."""
    try:
        salida = subprocess.run(
            ["pmset", "-g", "log"], stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL, text=True, check=False, timeout=30)
        if salida.returncode != 0:
            return []
        return intervalos_de_log(salida.stdout or "")
    except Exception:
        return []


def _leer_cache():
    """Dict guardado, o None si no hay archivo, está corrupto o no hay ruta."""
    if not _RUTA_CACHE:
        return None
    try:
        with open(_RUTA_CACHE, encoding="utf-8") as archivo:
            datos = json.load(archivo)
        return datos if isinstance(datos, dict) else None
    except Exception:
        return None


def _guardar_cache(waketime, pares):
    """Escribe el JSON de forma atómica; un fallo nunca rompe la medición."""
    if not _RUTA_CACHE:
        return
    try:
        os.makedirs(os.path.dirname(_RUTA_CACHE), exist_ok=True)
        temporal = _RUTA_CACHE + ".tmp"
        with open(temporal, "w", encoding="utf-8") as archivo:
            json.dump({"waketime": waketime, "intervalos": pares}, archivo)
        os.replace(temporal, _RUTA_CACHE)
    except Exception:
        pass


def leer() -> list[tuple[float, float]]:
    """Intervalos de la pasada: memorable, y sin `pmset` si no hubo despertar.

    `sysctl` decide. Con el mismo waketime se reusa el JSON; con otro (o sin
    `sysctl`/archivo) se corre `pmset` y se refresca el JSON con las últimas
    48 h. El recorte lo decide el motor con la misma primitiva que el núcleo.
    """
    actual = _waketime()
    guardado = _leer_cache() if actual is not None else None
    if (actual is not None and guardado is not None
            and guardado.get("waketime") == actual):
        return guardado.get("intervalos") or []
    pares = _leer_pmset()
    fin = time.time()
    recientes = _puente.llamar(
        "motor", {"op": "reloj.intervalos",
                  "desde": fin - REPOSO_CACHE_S, "hasta": fin,
                  "pares": [list(par) for par in pares]})["pares"]
    recientes = [tuple(par) for par in recientes]
    if actual is not None:
        _guardar_cache(actual, recientes)
    return recientes


def fuente(desde, hasta):
    """Puerto para `reposo.FUENTE`: memo por pasada, sin filtrar ventana.

    `core.reposo.intervalos` ya recorta cada par a la ventana del reloj que
    pregunta; la fuente entrega todos los tramos de la pasada.
    """
    global _MEMO
    if _MEMO is None:
        _MEMO = leer()
    return _MEMO


def instalar():
    """Publica la fuente, abre una pasada y apunta al JSON de la gestión."""
    global _MEMO, _RUTA_CACHE
    _MEMO = None
    try:
        from core import projects
        gest = projects.gestiones()
    except Exception:
        gest = []
    # La caché es de máquina, no de proyecto: la primera gestión registrada
    # (en producción, la del repo de la app) posee el único archivo.
    raiz = gest[0] if gest else None
    _RUTA_CACHE = os.path.join(raiz, ".sesiones", _CACHE_NOMBRE) if raiz else None
    reposo.FUENTE = fuente
