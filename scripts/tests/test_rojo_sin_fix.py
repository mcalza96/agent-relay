"""Candado QTEST-2 (dueño, 2026-11-18): antes del merge, el gate corre con la producción de la entrega
devuelta a la base y tiene que fallar. Atrapa el test escrito por IA que pasa aunque el fix no exista."""
import ast
import os
import re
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

    def test_test_que_detecta_el_fix_pasa_el_candado(self):
        self.rojo(self.commit({"src.py": "def f(): return 2\n", "test_src.py": TEST_QUE_DETECTA}))
        self.assertEqual(self.git("worktree", "list").count("\n"), 0, "el temporal no se retiró")

    def test_test_tautologico_bloquea(self):
        head = self.commit({"src.py": "def f(): return 2\n", "test_src.py": TEST_TAUTOLOGICO})
        with self.assertRaisesRegex(ValueError, "rojo sin el fix: el gate pasa con la producción de la base"):
            self.rojo(head)

    def test_produccion_sin_test_bloquea(self):
        # ROJO-PROSA: el rechazo no recomienda ningún flag (el --sin-rojo no existe en el argparse).
        head = self.commit({"src.py": "def f(): return 2\n"})
        with self.assertRaises(ValueError) as ctx:
            self.rojo(head)
        mensaje = str(ctx.exception)
        self.assertIn("rojo sin el fix", mensaje)
        self.assertNotIn("--", mensaje)

    def test_solo_prosa_no_corre_el_rojo(self):
        # ROJO-PROSA candado 1: un PR solo con .md no es producción; vuelve en
        # silencio (registrar-pr/mergear no corren el rojo) sin dejar fila.
        head = self.commit({"SKILL.md": "# prosa\n"})
        with patch.object(dw, "_correr_en_temporal") as correr:
            self.assertIsNone(self.rojo(head))
        correr.assert_not_called()

    def test_prosa_no_enmascara_codigo_sin_detectar(self):
        # ROJO-PROSA candado 2: .md junto a .py sin test que lo detecte sigue en rojo.
        head = self.commit({"src.py": "def f(): return 2\n", "docs.md": "# prosa\n"})
        with self.assertRaisesRegex(ValueError, "rojo sin el fix"):
            self.rojo(head)

    def test_prosa_junto_a_fix_detectado_pasa(self):
        head = self.commit({"src.py": "def f(): return 2\n", "test_src.py": TEST_QUE_DETECTA,
                            "notas.md": "# prosa\n"})
        with patch.object(dw, "_correr_en_temporal", wraps=dw._correr_en_temporal) as correr:
            self.assertIsNone(self.rojo(head))
        correr.assert_called_once()  # la prosa no evita que el rojo corra sobre el código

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
        produccion = ["src/a.py", "lib/a.ts", "contest.py", "latest.go"]
        prosa = ["README.md", "SKILL.md", "docs/notas.md"]
        self.assertEqual([p for p in tests if not dw.ES_TEST.search(p)], [])
        self.assertEqual([p for p in produccion if dw.ES_TEST.search(p)], [])
        self.assertEqual([p for p in produccion if dw.ES_PROSA.search(p)], [])
        self.assertEqual([p for p in prosa if not dw.ES_PROSA.search(p)], [])
        self.assertEqual([p for p in prosa if dw.ES_TEST.search(p)], [])


class FlagsCitadosExistenEnArgparseTest(unittest.TestCase):
    """Candado ROJO-PROSA-3 (ticket): ningún mensaje de error de dev_worktree.py
    recomienda un flag que no exista en su argparse."""

    def test_toda_flag_citada_en_un_error_existe_en_argparse(self):
        arbol = ast.parse(Path(dw.__file__).read_text(encoding="utf-8"))
        cli = set()
        for nodo in ast.walk(arbol):
            if (isinstance(nodo, ast.Call) and isinstance(nodo.func, ast.Attribute)
                    and nodo.func.attr == "add_argument" and nodo.args):
                for sub in ast.walk(nodo.args[0]):
                    if (isinstance(sub, ast.Constant) and isinstance(sub.value, str)
                            and sub.value.startswith("--")):
                        cli.add(sub.value)
        self.assertIn("--candados-ok", cli)  # sanidad: el argparse sí se leyó
        textos = []
        for nodo in ast.walk(arbol):
            if isinstance(nodo, ast.Raise) and isinstance(getattr(nodo, "exc", None), ast.Call):
                textos.append(nodo.exc)
            elif (isinstance(nodo, ast.Call) and isinstance(nodo.func, ast.Attribute)
                    and nodo.func.attr == "exit" and nodo.args):
                textos.append(nodo)
        literales = [" ".join(s.value for s in ast.walk(nodo)
                              if isinstance(s, ast.Constant) and isinstance(s.value, str))
                     for nodo in textos]
        self.assertTrue(literales, "no se encontró ningún mensaje de error literal")
        # Las citas de comandos externos (p. ej. `git rebase --continue`) no son
        # flags de este CLI y quedan fuera del candado.
        cita_git = re.compile(r"\bgit\s+[a-z-]+\s+--[a-z-]+")
        faltantes = {}
        for i, texto in enumerate(literales):
            for flag in re.findall(r"--[a-z][a-z-]*", cita_git.sub("", texto)):
                if flag not in cli:
                    faltantes.setdefault(flag, []).append(i)
        self.assertEqual(faltantes, {})



if __name__ == "__main__":
    unittest.main()
