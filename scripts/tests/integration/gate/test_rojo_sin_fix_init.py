"""ROJO-SIN-FIX-INIT: `__init__.py` y `conftest.py` de las carpetas de tests son código de
soporte que los tests importan; para el rojo-sin-fix cuentan como producción. Si `ES_TEST` los
clasifica como tests, `superponer()` copia el fix sobre la base y el chequeo prueba el fix
contra sí mismo (verde vacuo, PR 352)."""
import io
import os
import unittest
from pathlib import Path

_AQUI = Path(__file__).resolve().parent

from gate import runner as dw_gate  # noqa: E402

F_INICIAL = "def f(): return 1\n"
F_FIX = "def f(): return 2\n"
TEST_DEPENDE_DEL_FIX = ("import unittest\nfrom tests import f\n"
                        "class T(unittest.TestCase):\n"
                        "    def test_f(self): self.assertEqual(f(), 2)\n")


class ClasificacionTest(unittest.TestCase):
    """El único punto cambiado: el regex `ES_TEST`."""

    def test_un_test_nuevo_sigue_siendo_test(self):
        for ruta in ("tests/test_x.py", "scripts/tests/test_x.py", "test_x.py",
                     "tests/sub/test_x.py", "tests/test_conftest.py"):
            with self.subTest(ruta=ruta):
                self.assertIsNotNone(dw_gate.ES_TEST.search(ruta))

    def test_clasificacion_de_varios_lenguajes_no_cambia(self):
        tests = ["scripts/tests/x.py", "test_a.py", "a_test.go", "lib/a.test.ts",
                 "b.spec.js", "src/__tests__/c.js", "FooTest.java", "a_spec.rb", "spec/x.rb"]
        produccion = ["src/a.py", "lib/a.ts", "contest.py", "latest.go", "README.md"]
        self.assertEqual([p for p in tests if not dw_gate.ES_TEST.search(p)], [])
        self.assertEqual([p for p in produccion if dw_gate.ES_TEST.search(p)], [])


if __name__ == "__main__":
    unittest.main()
