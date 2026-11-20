"""Candado QTEST-2 (dueño, 2026-11-18): antes del merge, el gate corre con la producción de la entrega
devuelta a la base y tiene que fallar. Atrapa el test escrito por IA que pasa aunque el fix no exista."""
import os
import subprocess
import sys
import tempfile
import unittest
from integracion import salta_en_rapido
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
import dev_worktree as dw  # noqa: E402

TEST_QUE_DETECTA = "import unittest, src\nclass T(unittest.TestCase):\n    def test_f(self): self.assertEqual(src.f(), 2)\n"
TEST_TAUTOLOGICO = "import unittest, src\nclass T(unittest.TestCase):\n    def test_f(self): self.assertEqual(src.f(), src.f())\n"


@salta_en_rapido
class RojoSinFixTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.repo = Path(self.tmp.name) / "app"
        self.repo.mkdir()
        self.git("init", "-q", "-b", "main")
        (self.repo / ".scrum.toml").write_text("gate = 'python3 -m unittest -q'\n")
        self.base = self.commit({"src.py": "def f(): return 1\n", "test_base.py": (  # suite verde en la base
            "import unittest, src\nclass B(unittest.TestCase):\n    def test_existe(self): self.assertTrue(callable(src.f))\n")})
        self.lock = patch.dict(os.environ, {"VERIFICAR_COMMIT_LOCK_DIR": str(Path(self.tmp.name) / "candado")})
        self.lock.start()

    def tearDown(self):
        self.lock.stop()
        self.tmp.cleanup()

    def git(self, *args):
        return subprocess.run(["git", "-C", str(self.repo), *args], capture_output=True, text=True,
                              check=True).stdout.strip()

    def commit(self, files):
        for ruta, texto in files.items():
            (self.repo / ruta).write_text(texto)
            self.git("add", ruta)
        self.git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "c")
        return self.git("rev-parse", "HEAD")

    def rojo(self, head):
        dw._rojo_sin_fix(str(self.repo), self.base, head)

    def _base_sin_tests(self):
        """Base sin ningún test: la corrida revertida da `Ran 0 tests` (código 5)."""
        self.git("rm", "-q", "test_base.py")
        self.git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "base sin tests")
        return self.git("rev-parse", "HEAD")

    def test_base_sin_tests_bloquea(self):
        base = self._base_sin_tests()
        head = self.commit({"src.py": "def f(): return 2\n"})
        with self.assertRaisesRegex(ValueError, "ningún test.*--sin-rojo"):
            dw._rojo_sin_fix(str(self.repo), base, head)

    def test_base_sin_tests_con_motivo_pasa(self):
        base = self._base_sin_tests()
        head = self.commit({"src.py": "def f(): return 2\n"})
        dw._rojo_sin_fix(str(self.repo), base, head, sin_rojo="solo formato, sin cambio de comportamiento")
        self.assertEqual(self.git("worktree", "list").count("\n"), 0, "el temporal no se retiró")

    def test_test_que_detecta_el_fix_pasa_el_candado(self):
        self.rojo(self.commit({"src.py": "def f(): return 2\n", "test_src.py": TEST_QUE_DETECTA}))
        self.assertEqual(self.git("worktree", "list").count("\n"), 0, "el temporal no se retiró")

    def test_test_tautologico_bloquea(self):
        head = self.commit({"src.py": "def f(): return 2\n", "test_src.py": TEST_TAUTOLOGICO})
        with self.assertRaisesRegex(ValueError, "rojo sin el fix: el gate pasa con la producción de la base"):
            self.rojo(head)

    def test_produccion_sin_test_bloquea(self):
        with self.assertRaisesRegex(ValueError, "--sin-rojo"):
            self.rojo(self.commit({"src.py": "def f(): return 2\n"}))

    def test_archivo_nuevo_de_produccion_se_borra_al_revertir(self):
        test = "import unittest, nuevo\nclass T(unittest.TestCase):\n    def test_g(self): self.assertEqual(nuevo.g(), 3)\n"
        head = self.commit({"nuevo.py": "def g(): return 3\n", "test_nuevo.py": test})
        try:
            self.rojo(head)
        except ValueError:
            self.fail("el gate debió fallar sin nuevo.py: ningún test detecta el fix")

    def test_solo_tests_no_corre_el_gate(self):
        head = self.commit({"test_src.py": TEST_TAUTOLOGICO})
        with patch.object(dw, "_correr_en_temporal") as correr:
            self.rojo(head)
        correr.assert_not_called()

    def test_clasifica_tests_de_varios_lenguajes(self):
        tests = ["scripts/tests/x.py", "test_a.py", "a_test.go", "lib/a.test.ts", "b.spec.js",
                 "src/__tests__/c.js", "FooTest.java", "a_spec.rb", "spec/x.rb"]
        produccion = ["src/a.py", "lib/a.ts", "contest.py", "latest.go", "README.md"]
        self.assertEqual([p for p in tests if not dw.ES_TEST.search(p)], [])
        self.assertEqual([p for p in produccion if dw.ES_TEST.search(p)], [])



if __name__ == "__main__":
    unittest.main()
