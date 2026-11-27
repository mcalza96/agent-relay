"""ROJO-CARGA-LEGITIMA: un error de carga solo es legítimo si el diff agrega
el nombre que cita, y todos los errores de la corrida deben ser legítimos.

Unitario: dobla `dw_gate.git` (`diff --name-status` y `show`), sin procesos.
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


class RojoCargaLegitimaTest(unittest.TestCase):
    def _clasificar(self, mensajes, diff="", base="", head=""):
        def git(project, *args):
            if args[:2] == ("diff", "--name-status"):
                return diff
            if args[0] == "show":
                return base if args[1].startswith("base:") else head
            raise AssertionError(f"git inesperado: {args}")
        buf = io.StringIO()
        with patch.object(dw_gate, "git", side_effect=git), contextlib.redirect_stdout(buf):
            return dw_rojo._carga_legitima("proj", "base", "head", mensajes), buf.getvalue()

    def test_simbolo_agregado_por_el_diff_es_legitimo(self):
        mensaje = "ImportError: cannot import name 'nuevo' from 'dw.lineas' (…/dw/lineas.py)"
        res, salida = self._clasificar(mensaje, "M\tscripts/dw/lineas.py\n",
                                       "def vieja(): pass\n", "def nuevo(): pass\ndef vieja(): pass\n")
        self.assertEqual(res, ["nuevo"])
        self.assertIn("'nuevo'", salida)
        self.assertIn("rojo legítimo", salida)

    def test_simbolo_que_ya_estaba_en_la_base_no_cuenta(self):
        mensaje = "ImportError: cannot import name 'nuevo' from 'dw.lineas'"
        res, _ = self._clasificar(mensaje, "M\tscripts/dw/lineas.py\n",
                                  "def nuevo(): pass\n", "def nuevo(): pass\ndef otra(): pass\n")
        self.assertEqual(res, [])

    def test_simbolo_ausente_tambien_en_el_head_no_cuenta(self):
        mensaje = "ImportError: cannot import name 'nuevo' from 'dw.lineas'"
        res, _ = self._clasificar(mensaje, "M\tscripts/dw/lineas.py\n",
                                  "def vieja(): pass\n", "def vieja(): pass\n")
        self.assertEqual(res, [])

    def test_nombre_de_modulo_tocado_no_basta(self):
        # El falso positivo medido en el ticket: modificar gestion.py no agrega
        # `no_existe`, así que el import roto no puede ser rojo legítimo.
        mensaje = "ImportError: cannot import name 'no_existe' from 'gestion'"
        res, _ = self._clasificar(mensaje, "M\tscripts/gestion.py\n",
                                  "def gestion(): pass\n", "def gestion(): pass\ndef otra(): pass\n")
        self.assertEqual(res, [])

    def test_nombre_que_solo_aparece_en_el_test_no_cuenta(self):
        mensaje = "ImportError: cannot import name 'nuevo' from 'x'"
        res, _ = self._clasificar(mensaje, "A\tscripts/dw/test_nuevo.py\n",
                                  "", "def nuevo(): pass\n")
        self.assertEqual(res, [])

    def test_otras_causas_de_carga_no_cuentan(self):
        for mensaje in ("SyntaxError: invalid syntax",
                        "NameError: name 'x' is not defined",
                        "ModuleNotFoundError: No module named 'x'"):
            with self.subTest(mensaje=mensaje):
                res, _ = self._clasificar(mensaje, "M\tscripts/dw/lineas.py\n", "", "")
                self.assertEqual(res, [])

    def test_archivo_agregado_sigue_contando(self):
        res, _ = self._clasificar("ModuleNotFoundError: No module named 'nuevo'",
                                  "A\tscripts/dw/nuevo.py\n")
        self.assertEqual(res, ["nuevo"])

    def test_otro_lenguaje_sigue_contando(self):
        res, _ = self._clasificar("Cannot find module './modulo-que-no-existe.js'",
                                  "A\ttests/modulo-que-no-existe.js\n")
        self.assertEqual(res, ["modulo-que-no-existe.js"])

    def test_todos_los_errores_deben_ser_legitimos(self):
        legitimo = "ImportError: cannot import name 'nuevo' from 'dw.lineas'"
        ilegitimo = "ImportError: cannot import name 'otro' from 'dw.lineas'"
        diff = "M\tscripts/dw/lineas.py\n"
        for mensajes in ([legitimo, ilegitimo], [ilegitimo, legitimo]):
            with self.subTest(mensajes=mensajes):
                res, _ = self._clasificar(mensajes, diff, "", "def nuevo(): pass\n")
                self.assertEqual(res, [])

    def test_varios_errores_legitimos_se_aceptan(self):
        mensaje = "ImportError: cannot import name 'nuevo' from 'dw.lineas'"
        res, salida = self._clasificar([mensaje, mensaje], "M\tscripts/dw/lineas.py\n",
                                       "", "def nuevo(): pass\n")
        self.assertEqual(res, ["nuevo"])
        self.assertIn("rojo legítimo", salida)


if __name__ == "__main__":
    unittest.main()
