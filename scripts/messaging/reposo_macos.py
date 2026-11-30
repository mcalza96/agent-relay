"""RELOJ-SIN-REPOSO (R3): adaptador de macOS para la fuente de reposo.

Fuera del núcleo: aquí viven el formato de `pmset -g log` y el proceso.
`core/reposo.py` solo recibe pares `(inicio, fin)` en epoch y no sabe que
existe macOS. `instalar()` publica la fuente en `reposo.FUENTE` y abre una
pasada nueva: el log se lee UNA vez por pasada (memo), aunque lo consulten
varios relojes del mismo `check` o barrido. Si no hay `pmset`, falla o el
formato cambia, la fuente devuelve `()` y el reloj sigue siendo el de pared.
"""
from __future__ import annotations

import datetime
import re
import subprocess

from core import reposo

_LINEA = re.compile(
    r"^(\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}) ([+-]\d{4})\s+(Sleep|Wake|DarkWake)\b(.*)$")
_SECS = re.compile(r"\b(\d+) secs\b")

_MEMO = None  # None = pasada sin leer; instalar() lo reinicia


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


def leer() -> list[tuple[float, float]]:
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
    """Publica la fuente y abre una pasada nueva (memo vacío)."""
    global _MEMO
    _MEMO = None
    reposo.FUENTE = fuente
