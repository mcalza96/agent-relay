"""Candado QTEST-2 (dueño, 2026-11-18): antes del merge, el gate corre con la producción de la entrega
devuelta a la base y tiene que fallar. Atrapa el test escrito por IA que pasa aunque el fix no exista."""
import ast
import contextlib
import io
import json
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

    def _base_sin_tests(self):
        """Base sin ningún test: la corrida revertida da `Ran 0 tests` (código 5)."""
        self.git("rm", "-q", "test_base.py")
        self.git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "base sin tests")
        return self.git("rev-parse", "HEAD")

    def test_base_sin_tests_bloquea(self):
        base = self._base_sin_tests()
        head = self.commit({"src.py": "def f(): return 2\n"})
        with self.assertRaisesRegex(ValueError, "no agrega ni modifica tests ejecutables.*--sin-rojo"):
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
        with self.assertRaisesRegex(ValueError, "rojo sin el fix: los tests del PR pasan sobre la base"):
            self.rojo(head)

    def test_produccion_sin_test_bloquea(self):
        # ROJO-PROSA enhebrado en el rojo acotado (ROJO-EN-REGISTRO gana): el
        # --sin-rojo SÍ existe en el argparse, así que el rechazo lo cita; lo
        # que el candado exige es que toda flag citada exista (ver
        # FlagsCitadosExistenEnArgparseTest).
        with self.assertRaisesRegex(ValueError, "--sin-rojo"):
            self.rojo(self.commit({"src.py": "def f(): return 2\n"}))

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

    def test_solo_tests_corre_acotado_sin_suite_completa(self):
        # ROJO-EN-REGISTRO: un PR que solo toca tests también corre el rojo,
        # acotado a esos tests y nunca la suite completa.
        head = self.commit({"test_src.py": TEST_TAUTOLOGICO})
        with patch.object(dw, "_correr_en_temporal", wraps=dw._correr_en_temporal) as correr:
            with self.assertRaisesRegex(ValueError, "pasan sobre la base"):
                self.rojo(head)
        self.assertEqual(len(correr.call_args_list), 1)
        comando = correr.call_args_list[0][0][2]
        self.assertIn("test_src", comando)
        self.assertNotIn("discover", comando)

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


@salta_en_rapido
class SinRojoSubcomandoTest(unittest.TestCase):
    """Candado QTEST-4-R2 (técnica claude M-1168): `--sin-rojo` existe en el subcomando
    real `mergear --pr` (retoque) y llega a `_al_dia`/`_rojo_sin_fix`.

    El hueco era que solo el test unitario pasaba el flag a la función: el error lo
    sugería pero ningún subcomando lo definía. Estos tests invocan `dw.main(argv)` con
    GH y merge simulados y gate real, y cubren por la vía real también el mensaje
    nuevo («los tests del PR pasan sobre la base»): esa rama tampoco perdonaba sin motivo.
    """

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        base = Path(self.tmp.name)
        self.repo = base / "app"
        self.repo.mkdir()
        self.gestion = base / "gestion"
        self.inbox = self.gestion / "inbox"
        (self.inbox / ".lanzar").mkdir(parents=True)
        (self.inbox / ".lanzar" / "log").write_text(json.dumps({"project": str(self.repo)}) + "\n")
        self.git("init", "-q", "-b", "main")
        self.git("config", "user.email", "t@t")
        self.git("config", "user.name", "t")
        self.git("config", "core.hooksPath", "/dev/null")
        (self.repo / ".scrum.toml").write_text("gate = 'python3 -m unittest -q'\n"
                                               f'gestion = "{self.gestion}"\n')
        self.base = self.commit({"src.py": "def f(): return 1\n", "test_base.py": (
            "import unittest, src\nclass B(unittest.TestCase):\n    def test_existe(self): self.assertTrue(callable(src.f))\n")})
        self.git("remote", "add", "origin", str(self.repo))
        self.lock = patch.dict(os.environ, {"VERIFICAR_COMMIT_LOCK_DIR": str(base / "candado")})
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
        self.git("commit", "-qm", "c")
        return self.git("rev-parse", "HEAD")

    def cabeza_en_rama(self, files):
        """Head del retoque en su rama: origin/main queda en la base."""
        self.git("checkout", "-qb", "retoque")
        return self.commit(files)

    def por_argv(self, head, argv):
        """Subcomando real por argv, con GH y merge simulados y gate real."""
        import pr_watch
        import despliegue
        vista = json.dumps({"state": "OPEN", "baseRefName": "main",
                            "headRefOid": head, "additions": 1})
        with patch.object(pr_watch, "_gh", return_value=vista), \
                patch.object(dw, "_merge_pr", return_value="0" * 40), \
                patch.object(dw, "sync_main"), \
                patch.object(despliegue, "estado", return_value={"estado": "simulado"}):
            fuera, error = io.StringIO(), io.StringIO()
            with contextlib.redirect_stdout(fuera), contextlib.redirect_stderr(error):
                try:
                    rc = dw.main(["mergear", str(self.inbox), *argv])
                except SystemExit as exc:
                    return exc.code, None, error.getvalue()
            lineas = fuera.getvalue().strip().splitlines()
            return rc, json.loads(lineas[-1]), error.getvalue()

    def base_sin_tests(self):
        self.git("rm", "-q", "test_base.py")
        self.git("commit", "-qm", "base sin tests")
        return self.git("rev-parse", "HEAD")

    def cabeza_vacia_real(self):
        """Head que en la base no aporta tests ejecutables: `testx.py` no lo
        clasifica ES_TEST como test, así que el rojo acotado lo rechaza antes
        de correr (ROJO-EN-REGISTRO). Sin este rodeo, `gate()` rechaza (5)
        antes de llegar."""
        self.base_sin_tests()
        return self.cabeza_en_rama({"src.py": "def f(): return 2\n", "testx.py": TEST_QUE_DETECTA})

    def test_sin_rojo_llega_por_subcomando_base_vacia(self):
        head = self.cabeza_vacia_real()
        rc, data, _ = self.por_argv(head, ["--pr", "7", "--sin-rojo", "solo formato"])
        self.assertEqual(rc, 0)
        self.assertTrue(data["retoque"])
        self.assertEqual(data["sin_rojo"], "solo formato")

    def test_subcomando_rechaza_base_vacia_sin_motivo(self):
        head = self.cabeza_vacia_real()
        rc, data, err = self.por_argv(head, ["--pr", "7"])
        self.assertEqual(rc, 2)
        self.assertIsNone(data)
        self.assertRegex(err, "no agrega ni modifica tests ejecutables.*--sin-rojo")

    def test_subcomando_cubre_rojo_pasa_en_base(self):
        head = self.cabeza_en_rama({"src.py": "def f(): return 2\n", "test_src.py": TEST_TAUTOLOGICO})
        rc, data, err = self.por_argv(head, ["--pr", "7"])
        self.assertEqual(rc, 2)
        self.assertIsNone(data)
        self.assertIn("los tests del PR pasan sobre la base", err)

    def test_sin_rojo_perdona_gate_que_pasa_en_base(self):
        head = self.cabeza_en_rama({"src.py": "def f(): return 2\n", "test_src.py": TEST_TAUTOLOGICO})
        rc, data, _ = self.por_argv(head, ["--pr", "7", "--sin-rojo", "refactor sin cambio de comportamiento"])
        self.assertEqual(rc, 0)
        self.assertEqual(data["sin_rojo"], "refactor sin cambio de comportamiento")

    def test_sin_rojo_con_pedido_se_rechaza(self):
        rc, data, err = self.por_argv("0" * 40, ["--pedido", "T-1--PM-test--001", "--sin-rojo", "m"])
        self.assertEqual(rc, 2)
        self.assertIsNone(data)
        self.assertIn("--sin-rojo solo vale en el retoque", err)



if __name__ == "__main__":
    unittest.main()
