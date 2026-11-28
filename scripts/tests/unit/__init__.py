"""Tests rápidos en subcarpetas: `scripts/` en `sys.path` una sola vez.

Con `discover -s scripts/tests` la raíz de imports es `scripts/tests`. Un test
movido a `unit/<paquete>/` no debe tocar su cabecera para importar el núcleo:
este paquete lo pone en el path antes de importar el módulo de test. El guard
evita duplicarlo cuando también se importa `integration/`.
"""
import sys
from pathlib import Path

_SCRIPTS = str(Path(__file__).resolve().parents[2])
if _SCRIPTS not in sys.path:
    sys.path.insert(0, _SCRIPTS)
