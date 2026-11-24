"""ROJO-IMPORT-NOMBRE: el submódulo de `cannot import name X from Y` también cuenta.

`_carga_del_pr` tomaba solo el grupo 2 (el paquete `dw`) de `_NOMBRE_RE` y
descartaba el grupo 1 (`X`, el submódulo que agrega la PR). Por eso un test
que importa `from dw import nuevo` sobre una PR que agrega `dw/nuevo.py`
salía como «el test no carga sobre la base» en vez de rojo legítimo.

Unitario: no lanza procesos; el diff se dobla con `patch.object(dw_gate, 'git')`.
"""
import os
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))

from dw import gate as dw_gate  # noqa: E402
from dw import rojo as dw_rojo  # noqa: E402


class RojoImportNombreTest(unittest.TestCase):
    def _carga(self, salida, diff):
        with patch.object(dw_gate, "git", return_value=diff):
            return dw_rojo._carga_del_pr("proj", "base", "head", salida)

    def test_submodulo_agregado_por_el_pr_cuenta_como_ausente(self):
        # Rojo sin el fix: hoy devuelve [] porque solo mira el paquete `dw`.
        salida = "ImportError: cannot import name 'nuevo' from 'dw'\n"
        diff = "scripts/dw/nuevo.py\nscripts/dw/test_nuevo.py\n"
        self.assertEqual(self._carga(salida, diff), ["nuevo"])

    def test_submodulo_sin_archivo_agregado_sigue_siendo_test_roto(self):
        # El carve-out no se ensancha: sin `x.py` en el diff, no hay rojo.
        salida = "ImportError: cannot import name 'x' from 'dw'\n"
        diff = "scripts/dw/test_x.py\n"
        self.assertEqual(self._carga(salida, diff), [])


if __name__ == "__main__":
    unittest.main()
