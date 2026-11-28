"""Tests de integración en subcarpetas: `scripts/` en `sys.path` una sola vez.

Simétrico a `unit/`: con `discover -s scripts/tests` la raíz de imports es
`scripts/tests`, así que un test movido a `integration/<paquete>/` importa el
núcleo sin cambiar su cabecera. El guard evita duplicar la entrada cuando
también se importa `unit/`.
"""
import sys
from pathlib import Path

_SCRIPTS = str(Path(__file__).resolve().parents[2])
if _SCRIPTS not in sys.path:
    sys.path.insert(0, _SCRIPTS)
