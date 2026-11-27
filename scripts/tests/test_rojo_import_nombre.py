"""ROJO-IMPORT-NOMBRE: la regla de carga compara nombres, sin lenguaje.

Antes `_carga_del_pr` miraba regex de módulos Python (`No module named`,
`cannot import name`) y solo el grupo del paquete. Ahora el clasificador único
de ROJO-CARGA-LEGITIMA toma los nombres entre comillas del mensaje y exige que
el diff los agregue: archivo nuevo o identificador nuevo en producción.

Unitario: dobla `dw_gate.git` con `diff --name-status` y `show`, sin procesos.
"""
import contextlib
import io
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
        def git(project, *args):
            if args[:2] == ("diff", "--name-status"):
                return diff
            if args[0] == "show":
                return ""
            raise AssertionError(f"git inesperado: {args}")
        buf = io.StringIO()
        with patch.object(dw_gate, "git", side_effect=git), contextlib.redirect_stdout(buf):
            return dw_rojo._carga_legitima("proj", "base", "head", mensaje)

    def test_archivo_agregado_por_el_pr_cuenta_como_ausente(self):
        mensaje = "ModuleNotFoundError: No module named 'nuevo'"
        diff = "A\tscripts/dw/nuevo.py\nA\tscripts/dw/test_nuevo.py\n"
        self.assertEqual(self._por_el_pr(mensaje, diff), ["nuevo"])

    def test_archivo_sin_archivo_agregado_sigue_siendo_test_roto(self):
        mensaje = "ModuleNotFoundError: No module named 'x'"
        diff = "A\tscripts/dw/test_x.py\n"
        self.assertEqual(self._por_el_pr(mensaje, diff), [])

    def test_otro_lenguaje_tambien_cuenta(self):
        mensaje = "Cannot find module './modulo-que-no-existe.js'"
        diff = "A\ttests/modulo-que-no-existe.js\nA\ttests/x.spec.ts\n"
        self.assertEqual(self._por_el_pr(mensaje, diff), ["modulo-que-no-existe.js"])


if __name__ == "__main__":
    unittest.main()
