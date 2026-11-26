"""JUNIT-SUBTEST: los subTests van al JUnit como testcase con failure/error.

Unitario: el adapter se llama en proceso sobre un módulo temporal, sin lanzar
subprocess (protocolo de tests, D-CT5). Cubre los dos candados del ticket y el
caso error, que la base de unittest cuenta aparte del failure.
"""
import contextlib
import io
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch
from xml.etree import ElementTree

SCRIPTS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SCRIPTS))
sys.path.insert(0, str(SCRIPTS.parent / "adapters" / "gate"))
import python_unittest  # noqa: E402
from dw import fallos as dw_fallos  # noqa: E402

ADAPTER = SCRIPTS.parent / "adapters" / "gate" / "python_unittest.py"

FUENTE_FALLA = """import unittest

class T(unittest.TestCase):
    def test_ok(self):
        pass

    def test_con_sub(self):
        for modo in ('bueno', 'malo'):
            with self.subTest(modo=modo):
                self.assertNotEqual(modo, 'malo')
"""

FUENTE_ERROR = """import unittest

class T(unittest.TestCase):
    def test_con_sub(self):
        with self.subTest(modo='boom'):
            raise RuntimeError('boom')
"""

FUENTE_PASA = """import unittest

class T(unittest.TestCase):
    def test_sub_pasa(self):
        for modo in ('uno', 'dos'):
            with self.subTest(modo=modo):
                self.assertTrue(modo)
"""


class JunitSubTestTest(unittest.TestCase):
    def _correr(self, nombre, fuente):
        """Corre el adapter en proceso; devuelve (codigo, casos, resumen del lector)."""
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        temporal_root = Path(temporal.name)
        (temporal_root / f"{nombre}.py").write_text(fuente, encoding="utf-8")
        junit = temporal_root / "junit.xml"
        argv = [str(ADAPTER), "correr", "--junit", str(junit), "--", nombre]
        with patch.object(sys, "argv", argv), \
             patch.object(python_unittest.os, "getcwd", return_value=str(temporal_root)), \
             contextlib.redirect_stdout(io.StringIO()):
            codigo = python_unittest._main()
        self.addCleanup(sys.modules.pop, nombre, None)
        resumen, aviso = dw_fallos._leer_junit_xml(str(junit))
        self.assertIsNone(aviso, aviso)
        return codigo, list(ElementTree.parse(junit).iter("testcase")), resumen

    def test_subtest_que_falla_es_testcase_con_failure_y_parametro(self):
        codigo, casos, resumen = self._correr("test_jsub_falla", FUENTE_FALLA)
        self.assertEqual(codigo, 1)
        fallos = [c for c in casos if c.find("failure") is not None]
        self.assertEqual(len(fallos), 1, [c.get("name") for c in casos])
        self.assertIn("modo='malo'", fallos[0].get("name", ""))
        self.assertEqual(dw_fallos.conteo(resumen),
                         {"corridos": 2, "fallidos": 1, "errores": 0, "saltados": 0})
        self.assertEqual(resumen["nombres"],
                         [f"{fallos[0].get('classname')} > {fallos[0].get('name')}"])

    def test_subtest_que_error_es_testcase_con_error_y_parametro(self):
        codigo, casos, resumen = self._correr("test_jsub_error", FUENTE_ERROR)
        self.assertEqual(codigo, 1)
        errores = [c for c in casos if c.find("error") is not None]
        self.assertEqual(len(errores), 1, [c.get("name") for c in casos])
        self.assertIn("modo='boom'", errores[0].get("name", ""))
        self.assertEqual(dw_fallos.conteo(resumen),
                         {"corridos": 1, "fallidos": 0, "errores": 1, "saltados": 0})

    def test_subtest_que_pasa_no_agrega_casos(self):
        codigo, casos, resumen = self._correr("test_jsub_pasa", FUENTE_PASA)
        self.assertEqual(codigo, 0)
        self.assertEqual([c.get("name") for c in casos], ["test_sub_pasa"])
        self.assertEqual(dw_fallos.conteo(resumen),
                         {"corridos": 1, "fallidos": 0, "errores": 0, "saltados": 0})


if __name__ == "__main__":
    unittest.main()
