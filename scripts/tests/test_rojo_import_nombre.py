"""ROJO-IMPORT-NOMBRE: la regla de carga compara nombres de archivo, sin lenguaje.

Antes `_carga_del_pr` miraba regex de módulos Python (`No module named`,
`cannot import name`) y solo el grupo del paquete. Ahora `_error_del_pr` toma
tokens del mensaje y los compara con nombres de archivo del diff: un test que
no carga por un archivo que el PR agrega es rojo legítimo, y lo dice.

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
    def _por_el_pr(self, mensaje, diff):
        with patch.object(dw_gate, "git", return_value=diff):
            return dw_rojo._error_del_pr("proj", "base", "head", mensaje)

    def test_archivo_agregado_por_el_pr_cuenta_como_ausente(self):
        mensaje = "ModuleNotFoundError: No module named 'nuevo'"
        diff = "scripts/dw/nuevo.py\nscripts/dw/test_nuevo.py\n"
        self.assertEqual(self._por_el_pr(mensaje, diff), ["nuevo.py"])

    def test_archivo_sin_archivo_agregado_sigue_siendo_test_roto(self):
        mensaje = "ModuleNotFoundError: No module named 'x'"
        diff = "scripts/dw/test_x.py\n"
        self.assertEqual(self._por_el_pr(mensaje, diff), [])

    def test_otro_lenguaje_tambien_cuenta(self):
        mensaje = "Cannot find module './modulo-que-no-existe.js'"
        diff = "tests/modulo-que-no-existe.js\ntests/x.spec.ts\n"
        self.assertEqual(self._por_el_pr(mensaje, diff), ["modulo-que-no-existe.js"])


if __name__ == "__main__":
    unittest.main()
