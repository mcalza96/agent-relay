"""Candado QTEST-2 (dueño, 2026-11-18): antes del merge, el gate corre con la producción de la entrega
devuelta a la base y tiene que fallar. Atrapa el test escrito por IA que pasa aunque el fix no exista."""
import contextlib
import io
import ast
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

from worktree import close as dw_cierre; from gate import runner as dw_gate  # noqa: E402
import cli.dev_worktree as dw  # noqa: E402
import repo_base  # noqa: E402
from core.paths import script  # noqa: E402 -- fuente real del módulo movido
from worktree_fixture import lento  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

TEST_QUE_DETECTA = "import unittest, src\nclass T(unittest.TestCase):\n    def test_f(self): self.assertEqual(src.f(), 2)\n"
TEST_TAUTOLOGICO = "import unittest, src\nclass T(unittest.TestCase):\n    def test_f(self): self.assertEqual(src.f(), src.f())\n"


@salta_en_rapido
@lento('git real: worktrees y commits sobre repos temporales')
class RojoSinFixTest(unittest.TestCase):
    def git_fixture(self, *args, **kwargs):
        """T1: git lo ejecuta el fixture; el test solo pide el resultado."""
        return self.git(*args, **kwargs)
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.repo = Path(self.tmp.name) / "app"
        repo_base.clonar(self.repo)
        config_local(self.repo).write_text("gate = 'python3 -m unittest -q'\n")
        self.base = self.commit({"src.py": "def f(): return 1\n", "test_base.py": (  # suite verde en la base
            "import unittest, src\nclass B(unittest.TestCase):\n    def test_existe(self): self.assertTrue(callable(src.f))\n")})
        self.lock = patch.dict(os.environ, {"VERIFICAR_COMMIT_LOCK_DIR": str(Path(self.tmp.name) / "candado")})
        self.lock.start()
        self.addCleanup(self.lock.stop)  # R3: se restaura aunque setUp falle después

    def tearDown(self):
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
        dw_gate._rojo_sin_fix(str(self.repo), self.base, head)

    def _base_sin_tests(self):
        """Base sin ningún test: la corrida revertida da `Ran 0 tests` (código 5)."""
        self.git("rm", "-q", "test_base.py")
        self.git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "base sin tests")
        return self.git("rev-parse", "HEAD")

    def test_base_sin_tests_bloquea(self):
        base = self._base_sin_tests()
        head = self.commit({"src.py": "def f(): return 2\n"})
        with self.assertRaisesRegex(ValueError, "no agrega ni modifica tests ejecutables.*--sin-rojo"):
            dw_gate._rojo_sin_fix(str(self.repo), base, head)

    def test_base_sin_tests_con_motivo_pasa(self):
        base = self._base_sin_tests()
        head = self.commit({"src.py": "def f(): return 2\n"})
        dw_gate._rojo_sin_fix(str(self.repo), base, head, sin_rojo="solo formato, sin cambio de comportamiento")
        self.assertEqual(self.git_fixture("worktree", "list").count("\n"), 0, "el temporal no se retiró")

    def test_test_que_detecta_el_fix_pasa_el_candado(self):
        self.rojo(self.commit({"src.py": "def f(): return 2\n", "test_src.py": TEST_QUE_DETECTA}))
        self.assertEqual(self.git_fixture("worktree", "list").count("\n"), 0, "el temporal no se retiró")

    def test_test_tautologico_bloquea(self):
        head = self.commit({"src.py": "def f(): return 2\n", "test_src.py": TEST_TAUTOLOGICO})
        with self.assertRaisesRegex(ValueError, "rojo sin el fix: los tests del PR pasan sobre la base"):
            self.rojo(head)

    def test_produccion_sin_test_bloquea(self):
        with self.assertRaisesRegex(ValueError, "--sin-rojo"):
            self.rojo(self.commit({"src.py": "def f(): return 2\n"}))

    def test_solo_prosa_no_corre_el_rojo(self):
        # ROJO-PROSA: un PR solo de .md no es producción: vuelve en silencio
        # sin correr el rojo.
        head = self.commit({"README.md": "# guía\n", "NOTAS.md": "texto\n"})
        with patch.object(dw_gate, "_correr_en_temporal", wraps=dw_gate._correr_en_temporal) as correr:
            self.assertIsNone(self.rojo(head))
        correr.assert_not_called()

    def test_prosa_no_enmascara_codigo_sin_detectar(self):
        # ROJO-PROSA: prosa junto a .py sin test que lo detecte → rojo igual que hoy.
        head = self.commit({"README.md": "# guía\n", "src.py": "def f(): return 2\n"})
        with self.assertRaisesRegex(ValueError, "no agrega ni modifica tests ejecutables"):
            self.rojo(head)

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
        with patch.object(dw_gate, "_correr_en_temporal", wraps=dw_gate._correr_en_temporal) as correr:
            with self.assertRaisesRegex(ValueError, "pasan sobre la base"):
                self.rojo(head)
        self.assertEqual(len(correr.call_args_list), 1)
        comando = correr.call_args_list[0][0][2]
        self.assertIn("test_src", comando)
        self.assertNotIn("discover", comando)

    def test_clasifica_tests_de_varios_lenguajes(self):
        # ROJO-POR-CONTRATO: el juez único es `tests_glob` del contrato.
        from core import receipt_contract as contrato
        with tempfile.TemporaryDirectory() as td:
            tests = ["scripts/tests/x.py", "test_a.py", "a_test.go", "lib/a.test.ts", "b.spec.js",
                     "src/__tests__/c.js", "FooTest.java", "a_spec.rb", "spec/x.rb"]
            produccion = ["src/a.py", "lib/a.ts", "contest.py", "latest.go", "README.md"]
            self.assertEqual([p for p in tests if not contrato.es_test(td, p)], [])
            self.assertEqual([p for p in produccion if contrato.es_test(td, p)], [])


@salta_en_rapido
@lento('git real: worktrees y commits sobre repos temporales')
class SinRojoSubcomandoTest(unittest.TestCase):
    """Candado QTEST-4-R2 (técnica claude M-1168): `--sin-rojo` existe en el subcomando
    real `mergear --pr` (retoque) y llega a `_rojo_sin_fix`.

    El hueco era que solo el test unitario pasaba el flag a la función: el error lo
    sugería pero ningún subcomando lo definía. Estos tests invocan `dw.main(argv)` con
    GH y merge simulados y gate real, y cubren por la vía real también el mensaje
    nuevo («los tests del PR pasan sobre la base»): esa rama tampoco perdonaba sin motivo.
    """

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        base = Path(self.tmp.name)
        self.repo = base / "app"
        repo_base.clonar(self.repo)
        self.gestion = base / "gestion"
        self.inbox = self.gestion / "inbox"
        (self.inbox / ".lanzar").mkdir(parents=True)
        (self.inbox / ".lanzar" / "log").write_text(json.dumps({"project": str(self.repo)}) + "\n")
        config_local(self.repo).write_text("gate = 'python3 -m unittest -q'\n"
                                               f'gestion = "{self.gestion}"\nmerge_autoriza = ["po"]\n')
        self.base = self.commit({"src.py": "def f(): return 1\n", "test_base.py": (
            "import unittest, src\nclass B(unittest.TestCase):\n    def test_existe(self): self.assertTrue(callable(src.f))\n")})
        self.git("remote", "add", "origin", str(self.repo))
        self.lock = patch.dict(os.environ, {"VERIFICAR_COMMIT_LOCK_DIR": str(base / "candado")})
        self.lock.start()
        self.addCleanup(self.lock.stop)  # R3: se restaura aunque setUp falle después

    def tearDown(self):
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
        import worktree.pr_watch as pr_watch
        import worktree.deploy as despliegue
        from worktree.approvals import aprobar
        root = str(self.inbox)
        (self.inbox / ".lanzar" / "log").write_text(json.dumps({"project": str(self.repo)}) + "\n")
        with patch.dict(os.environ, {"AGENT_RELAY_BUZON": "PO"}):
            aprobar(root, 7, head)
        vista = json.dumps({"state": "OPEN", "baseRefName": "main",
                            "headRefOid": head, "additions": 1})
        with patch.object(pr_watch, "_gh", return_value=vista), \
                patch.object(dw_cierre, "_merge_pr", return_value="0" * 40), \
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

    def test_sin_pedido_y_sin_rojo_se_rechaza_en_subcomando_base_vacia(self):
        # PO-TECNICO punto 3 (enmienda 15:0x): sin pedido no hay retoque, así que
        # --sin-rojo ya no llega al rojo: el subcomando rechaza antes con el
        # mensaje que manda a crear el pedido con un PM.
        head = self.cabeza_vacia_real()
        rc, data, err = self.por_argv(head, ["--pr", "7", "--sin-rojo", "solo formato"])
        self.assertEqual(rc, 2)                                   # antes: 0
        self.assertIsNone(data)                                   # antes: data["retoque"] es True
        self.assertIn("sin pedido: no hay retoque propio; crea el pedido con un PM", err)  # antes: sin_rojo == "solo formato"

    def test_subcomando_rechaza_base_vacia_sin_motivo(self):
        head = self.cabeza_vacia_real()
        rc, data, err = self.por_argv(head, ["--pr", "7"])
        self.assertEqual(rc, 2)
        self.assertIsNone(data)
        self.assertIn("sin pedido: no hay retoque propio; crea el pedido con un PM", err)  # antes: "no agrega ni modifica tests ... --sin-rojo"

    def test_subcomando_cubre_rechazo_sin_pedido(self):
        head = self.cabeza_en_rama({"src.py": "def f(): return 2\n", "test_src.py": TEST_TAUTOLOGICO})
        rc, data, err = self.por_argv(head, ["--pr", "7"])
        self.assertEqual(rc, 2)
        self.assertIsNone(data)
        self.assertIn("sin pedido: no hay retoque propio; crea el pedido con un PM", err)  # antes: "los tests del PR pasan sobre la base"

    def test_sin_rojo_no_perdona_rechazo_sin_pedido(self):
        head = self.cabeza_en_rama({"src.py": "def f(): return 2\n", "test_src.py": TEST_TAUTOLOGICO})
        rc, data, err = self.por_argv(head, ["--pr", "7", "--sin-rojo", "refactor sin cambio de comportamiento"])
        self.assertEqual(rc, 2)                                   # antes: 0
        self.assertIsNone(data)                                   # antes: sin_rojo == "refactor sin cambio de comportamiento"
        self.assertIn("sin pedido: no hay retoque propio; crea el pedido con un PM", err)

    def test_sin_rojo_con_pedido_se_rechaza(self):
        rc, data, err = self.por_argv("0" * 40, ["--pedido", "T-1--PM-test--001", "--sin-rojo", "m"])
        self.assertEqual(rc, 2)
        self.assertIsNone(data)
        self.assertIn("--sin-rojo solo vale en el retoque", err)



class FlagsCitadosExistenEnArgparseTest(unittest.TestCase):
    """Candado ROJO-PROSA punto 2: cada `--flag` citado en un mensaje de error
    existe en el argparse.

    Tras CORTE-DW el argparse vive en el shim `scripts/dev_worktree.py` y los
    mensajes en `scripts/dw/`: se escanean ambos. Las citas a git externo
    (`git rebase --continue`) quedan fuera: no son flags de la herramienta.
    """

    _FLAG_RE = re.compile(r"--[a-z][a-z0-9-]*")
    _GIT_RE = re.compile(r"\bgit\b")

    def _flags_de(self, nodo):
        """Flags que define un primer argumento de `add_argument`.

        Cubre el literal directo y el condicional del shim (`"--commit" if
        ... else "--integrado"`): ambas ramas existen, una por subcomando.
        """
        if isinstance(nodo, ast.Constant) and isinstance(nodo.value, str) \
                and nodo.value.startswith("--"):
            return [nodo.value]
        if isinstance(nodo, ast.IfExp):
            return self._flags_de(nodo.body) + self._flags_de(nodo.orelse)
        return []

    def _literales_de_error(self, arbol):
        for nodo in ast.walk(arbol):
            if isinstance(nodo, ast.Raise):
                for hijo in ast.walk(nodo):
                    if isinstance(hijo, ast.Constant) and isinstance(hijo.value, str):
                        yield hijo.value
            elif isinstance(nodo, ast.Call):
                fn = nodo.func
                nombre = fn.attr if isinstance(fn, ast.Attribute) else getattr(fn, "id", "")
                if nombre in ("exit", "error"):
                    for hijo in ast.walk(nodo):
                        if isinstance(hijo, ast.Constant) and isinstance(hijo.value, str):
                            yield hijo.value

    def test_toda_flag_citada_en_un_error_existe_en_argparse(self):
        raiz = Path(__file__).resolve().parents[3]
        fuentes = sorted((raiz / "dw").glob("*.py")) + [script("dev_worktree")]
        self.assertTrue(all(r.is_file() for r in fuentes), [str(r) for r in fuentes])
        definidos, citados = set(), {}
        for ruta in fuentes:
            arbol = ast.parse(ruta.read_text(encoding="utf-8"), filename=str(ruta))
            for nodo in ast.walk(arbol):
                if isinstance(nodo, ast.Call):
                    fn = nodo.func
                    nombre = fn.attr if isinstance(fn, ast.Attribute) else getattr(fn, "id", "")
                    if nombre == "add_argument":
                        for arg in nodo.args:
                            for flag in self._flags_de(arg):
                                definidos.add(flag)
                            break
            for literal in self._literales_de_error(arbol):
                if self._GIT_RE.search(literal):
                    continue
                for flag in self._FLAG_RE.findall(literal):
                    citados.setdefault(flag, []).append(ruta.name)
        self.assertTrue(definidos, "no se encontró ningún --flag en el argparse")
        faltantes = {f: sorted(set(rs)) for f, rs in citados.items() if f not in definidos}
        self.assertEqual(faltantes, {})



class MovimientoCli(unittest.TestCase):
    """R3 (M-1496): detector del movimiento a `scripts/cli/` que exige el registro."""

    def test_cli_existe_y_puente_es_el_modulo_nuevo(self):
        import importlib

        raiz = Path(__file__).resolve().parents[3]
        self.assertTrue((raiz / "cli").is_dir(), "scripts/cli/ no existe como directorio")
        self.assertIs(importlib.import_module("cli.dev_worktree"),
                      importlib.import_module("cli.dev_worktree"))


if __name__ == "__main__":
    unittest.main()
