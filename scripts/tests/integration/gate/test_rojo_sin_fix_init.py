"""ROJO-SIN-FIX-INIT: `__init__.py` y `conftest.py` de las carpetas de tests son código de
soporte que los tests importan; para el rojo-sin-fix cuentan como producción. Si `ES_TEST` los
clasifica como tests, `superponer()` copia el fix sobre la base y el chequeo prueba el fix
contra sí mismo (verde vacuo, PR 352)."""
import contextlib
import io
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

_AQUI = Path(__file__).resolve().parent

from integracion import salta_en_rapido  # noqa: E402
import repo_base  # noqa: E402
from worktree_fixture import lento  # noqa: E402
from gate import runner as dw_gate  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

F_INICIAL = "def f(): return 1\n"
F_FIX = "def f(): return 2\n"
TEST_DEPENDE_DEL_FIX = ("import unittest\nfrom tests import f\n"
                        "class T(unittest.TestCase):\n"
                        "    def test_f(self): self.assertEqual(f(), 2)\n")


class ClasificacionTest(unittest.TestCase):
    """El único punto cambiado: el regex `ES_TEST`."""

    def test_soporte_de_tests_no_es_test(self):
        for ruta in ("tests/__init__.py", "scripts/tests/__init__.py",
                     "tests/conftest.py", "tests/sub/conftest.py"):
            with self.subTest(ruta=ruta):
                self.assertFalse(dw_gate.ES_TEST.search(ruta) and not dw_gate.ES_SOPORTE.search(ruta))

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


@salta_en_rapido
@lento('fixture git real con worktree temporal y unittest anidado')
class RojoConSoporteTest(unittest.TestCase):
    """Fixture git real: el head cambia `tests/__init__.py` y agrega un test que depende de él."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        base = Path(self.tmp.name)
        self.repo = base / "app"
        repo_base.clonar(self.repo)
        config_local(self.repo).write_text("gate = 'python3 -m unittest -q'\n")
        self.base = self.commit({
            "src.py": "def g(): return 1\n",
            "tests/__init__.py": F_INICIAL,
            "tests/test_base.py": ("import unittest\nfrom tests import f\n"
                                   "class B(unittest.TestCase):\n"
                                   "    def test_f(self): self.assertEqual(f(), 1)\n"),
        })
        self.lock = patch.dict(os.environ, {"VERIFICAR_COMMIT_LOCK_DIR": str(base / "candado")})
        self.lock.start()
        self.addCleanup(self.lock.stop)

    def tearDown(self):
        self.tmp.cleanup()

    def git(self, *args):
        return subprocess.run(["git", "-C", str(self.repo), *args], capture_output=True, text=True,
                              check=True).stdout.strip()

    def commit(self, archivos):
        for ruta, texto in archivos.items():
            destino = Path(self.repo, ruta)
            destino.parent.mkdir(parents=True, exist_ok=True)
            destino.write_text(texto)
            self.git("add", ruta)
        self.git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "c")
        return self.git("rev-parse", "HEAD")

    def filas(self):
        return dw_gate._filas_gate(str(self.repo))

    def test_tests_del_pr_excluye_soporte_e_incluye_el_test_nuevo(self):
        head = self.commit({"tests/__init__.py": F_FIX,
                            "tests/conftest.py": "def pytest_configure(): pass\n",
                            "tests/test_nuevo.py": TEST_DEPENDE_DEL_FIX})
        self.assertEqual(dw_gate._tests_del_pr(str(self.repo), self.base, head),
                         ["tests/test_nuevo.py"])

    def test_fix_en_init_da_rojo_sobre_la_base(self):
        head = self.commit({"tests/__init__.py": F_FIX,
                            "tests/test_nuevo.py": TEST_DEPENDE_DEL_FIX})
        fuera = io.StringIO()
        with contextlib.redirect_stdout(fuera):
            verdict = dw_gate._rojo_sin_fix(str(self.repo), self.base, head, ticket="T", pr=1)
        self.assertIsNone(verdict, "el fix se superpuso: el test pasó sobre la base (verde vacuo)")
        self.assertIn("AssertionError", fuera.getvalue())
        fila = self.filas()[-1]
        self.assertEqual(fila["etapa"], "rojo-sin-fix")
        self.assertEqual(fila["resultado"], "rojo")

    def test_test_nuevo_se_sigue_superponiendo(self):
        head = self.commit({"src.py": "def g(): return 2\n",
                            "tests/test_src.py": ("import unittest, src\n"
                                                  "class T(unittest.TestCase):\n"
                                                  "    def test_g(self): self.assertEqual(src.g(), 2)\n")})
        fuera = io.StringIO()
        with contextlib.redirect_stdout(fuera):
            verdict = dw_gate._rojo_sin_fix(str(self.repo), self.base, head, ticket="T", pr=2)
        self.assertIsNone(verdict)
        self.assertEqual(self.filas()[-1]["resultado"], "rojo")


if __name__ == "__main__":
    unittest.main()
