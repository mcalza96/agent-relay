"""Bootstrap de aislamiento del candado global (QTEST-6 paso 1).

`python3 -m unittest discover -s scripts/tests` (sin -t) usa start_dir como
top-level e importa cada test_*.py como modulo top-level SIN ejecutar
scripts/tests/__init__.py. Como discovery carga TODOS los modulos antes de correr
el primer test, este modulo importa el paquete tests al cargarse, y ese import
ejecuta __init__.py, que fija VERIFICAR_COMMIT_LOCK_DIR a un tempdir propio del
proceso (logica unica: ver scripts/tests/__init__.py). Sin esto, un test que corre
gate() ve el candado global de la maquina y duerme de a 5 s si otro gate o suite
lo tiene tomado (asi salio el outlier de 397 s de la medicion de claude).
"""
import os
import sys
import unittest

_TESTS = os.path.dirname(os.path.abspath(__file__))
_SCRIPTS = os.path.dirname(_TESTS)
for _ruta in (_SCRIPTS, _TESTS):
    if _ruta not in sys.path:
        sys.path.insert(0, _ruta)
# El gate incremental importa módulos planos y no carga tests/__init__.py.
# Mantener rutas absolutas también en procesos hijos cuyo cwd cambia a un tmp.
_previo = os.environ.get("PYTHONPATH", "").split(os.pathsep)
os.environ["PYTHONPATH"] = os.pathsep.join(
    dict.fromkeys([_TESTS, _SCRIPTS, *(p for p in _previo if p)])
)

import tests  # noqa: E402,F401 -- ejecuta scripts/tests/__init__.py (logica unica)
from dw import gate as dw_gate  # noqa: E402 -- lee VERIFICAR_COMMIT_LOCK_DIR en cada llamada


class AislaCandadoTest(unittest.TestCase):
    def test_ve_dir_propio_y_no_el_global(self):
        lock = os.environ.get("VERIFICAR_COMMIT_LOCK_DIR")
        self.assertTrue(lock, "VERIFICAR_COMMIT_LOCK_DIR no fijado por scripts/tests/__init__.py")
        self.assertNotEqual(lock, dw_gate.GATE_LOCK)
        self.assertTrue(os.path.isdir(lock), lock)
        self.assertEqual(dw_gate._candado_ruta(), lock)
