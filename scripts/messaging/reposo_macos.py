"""RELOJ-SIN-REPOSO (R3/R5): adaptador de macOS para la fuente de reposo.

Fuera del núcleo: aquí viven el formato de `pmset -g log` y el proceso.
`core/reposo.py` solo recibe pares `(inicio, fin)` en epoch y no sabe que
existe macOS. `instalar()` publica la fuente en `reposo.FUENTE` y abre una
pasada nueva: el registro se consulta UNA vez por pasada (memo), aunque lo
pidan varios relojes del mismo `check` o barrido.

R5: antes de correr `pmset` se lee `sysctl -n kern.waketime` (instantáneo).
Si el waketime no cambió desde la lectura guardada, se reusan los intervalos
de `<gestion>/.sesiones/reposo.json` y no se lanza `pmset`. Solo cuando hubo
despertar se corre `pmset` y se guardan las últimas 48 h, nada más antiguo.
Si falla `sysctl` o el archivo, se comporta como antes: `pmset` (o reloj de
pared si eso también falla).
"""
from __future__ import annotations

import datetime
import json
import os
import re
import subprocess
import time

import core.thresholds as umbrales

from core import reposo

_LINEA = re.compile(
    r"^(\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}) ([+-]\d{4})\s+(Sleep|Wake|DarkWake)\b(.*)$")
_SECS = re.compile(r"\b(\d+) secs\b")
_WAKETIME = re.compile(r"\bsec\s*=\s*(\d+)")
_CACHE_NOMBRE = "reposo.json"

_MEMO = None  # None = pasada sin leer; instalar() lo reinicia
_RUTA_CACHE = None  # <gestion>/.sesiones/reposo.json; la fija instalar()


def intervalos_de_log(texto: str) -> list[tuple[float, float]]:
    """Pares epoch sleep→despertar de un log fijo de `pmset -g log`.

    La línea `Sleep ... N secs` ya trae su duración; si no la trae, se cierra
    con el `Wake`/`DarkWake` siguiente. Los `DarkWake` breves no se cuentan
    como reposo: solo cortan el tramo que estaba abierto.
    """
    pares = []
    abierto = None
    for linea in texto.splitlines():
        hallazgo = _LINEA.match(linea)
        if not hallazgo:
            continue
        fecha, zona, evento, resto = hallazgo.groups()
        momento = datetime.datetime.strptime(
            f"{fecha} {zona}", "%Y-%m-%d %H:%M:%S %z").timestamp()
        if evento == "Sleep":
            duracion = _SECS.search(resto)
            if duracion:
                if abierto is not None and momento > abierto:
                    pares.append((abierto, momento))
                fin = momento + int(duracion.group(1))
                if fin > momento:
                    pares.append((momento, fin))
                abierto = None
            elif abierto is None:
                abierto = momento
        elif abierto is not None:
            if momento > abierto:
                pares.append((abierto, momento))
            abierto = None
    return pares


def _waketime():
    """Segundo del último despertar según `sysctl`; None si no se puede leer."""
    try:
        salida = subprocess.run(
            ["sysctl", "-n", "kern.waketime"], stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL, text=True, check=False, timeout=30)
        if salida.returncode != 0:
            return None
        hallazgo = _WAKETIME.search(salida.stdout or "")
        return hallazgo.group(1) if hallazgo else None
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
    48 h. El recorte usa la misma primitiva que `core.reposo` usa para cada
    ventana, así que no hay una segunda regla de límites.
    """
    actual = _waketime()
    guardado = _leer_cache() if actual is not None else None
    if (actual is not None and guardado is not None
            and guardado.get("waketime") == actual):
        return guardado.get("intervalos") or []
    pares = _leer_pmset()
    fin = time.time()
    recientes = reposo.intervalos(
        fin - umbrales.reposo_cache_s, fin, lambda _a, _b: pares)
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
