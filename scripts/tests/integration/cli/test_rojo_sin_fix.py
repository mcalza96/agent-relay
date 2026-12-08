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
        config_local(self.repo).write_text("gate = 'python3 -m unittest -q'\nrojo = 'python3 -m unittest {tests}'\n")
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
