"""DRENAR-SOLO-FONDO: la cola del gate la drena solo el job de fondo.

Criterio del núcleo, independiente del harness: el fondo es el proceso que
launchd lanza como `barrido.py --fondo` (ETIQUETA_FONDO en `proyectos.py`). Se
reconoce por el argv del job, no por variables de sesión ni por qué agente
abrió el dev. `avanzar`/`drenar` reciben el veredicto del CLI y se niegan cuando
el llamador es ajeno: el dev se encola y listo, no drena desde su sesión.
"""
from __future__ import annotations

import os
import sys

FONDO_ARGV = "--fondo"
FONDO_SCRIPT = "barrido.py"
MENSAJE_SOLO_FONDO = (
    "[drenar] la cola la drena solo el fondo: el job de launchd "
    "`barrido.py --fondo`. Un dev se encola y listo; no corre avanzar ni "
    "drenar desde su sesión (sus gates hijos mueren al cerrarla)."
)


def es_fondo(argv=None) -> bool:
    """True solo para el argv del job de fondo; nunca mira variables de harness."""
    argv = list(sys.argv if argv is None else argv)
    return bool(argv) and os.path.basename(argv[0]) == FONDO_SCRIPT \
        and FONDO_ARGV in argv[1:]


def rechazar(fondo: bool) -> bool:
    """Guard del núcleo: False (con mensaje) si el llamador no es el fondo."""
    if fondo:
        return True
    print(MENSAJE_SOLO_FONDO, file=sys.stderr)
    return False
