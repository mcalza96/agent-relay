#!/usr/bin/env python3
"""Lectura de fallos de la salida de unittest para el gate."""
from __future__ import annotations

import re

_FALLO_RE = re.compile(r"^(?:FAIL|ERROR): .+$", re.MULTILINE)
# unittest delimita cada detalle de fallo con una línea de 70 '=' antes del
# encabezado FAIL/ERROR. Ese marco es del runner principal, no de los
# `OK`/`FAILED` que puedan intercalar subprocesos anidados en el traceback.
_ENCABEZADO_FALLO_RE = re.compile(r"^={20,}[ \t]*\r?\n((?:FAIL|ERROR): .+)$", re.MULTILINE)
_RAN_RE = re.compile(r"^Ran (\d+) tests? in ", re.MULTILINE)
_RESUMEN_RE = re.compile(r"^(?:OK|FAILED)\b(?: \(([^)]*)\))?", re.MULTILINE)


def _fallos_unittest(salida: str) -> list | None:
    """Líneas FAIL/ERROR del runner principal (el de más tests): sin JUnit el
    conteo dice «2 fallidos» pero no dice cuáles; ignora resúmenes anidados."""
    ran = list(_RAN_RE.finditer(salida or ""))
    if not ran:
        return None
    fin = max(ran, key=lambda m: int(m.group(1))).start()
    # Ancla el inicio en el encabezado real de unittest, no en el último
    # resumen: una corrida anidada puede imprimir su `OK` entre el FAIL de la
    # principal y el `Ran N` principal y, antes, eso dejaba el rango vacío.
    marca = _ENCABEZADO_FALLO_RE.search(salida, 0, fin)
    if marca:
        inicio = marca.start(1)
    else:
        resumenes = list(_RESUMEN_RE.finditer(salida, 0, fin))
        inicio = resumenes[-1].end() if resumenes else 0
    return [m.group(0).strip() for m in _FALLO_RE.finditer(salida, inicio, fin)] or None
