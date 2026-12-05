#!/usr/bin/env python3
"""GATE-HERMETICO: the suite never inherits the launcher PYTHONPATH.

A launcher running with PYTHONPATH pointing at a directory holding a
decoy `core/` package must not leak that package into the gate suite:
the suite resolves the tree's `core`, never the decoy. Red without the
fix (the builders copied the inherited value into the suite env).
"""
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import repo_base
from integracion import integracion
from worktree_fixture import lento
from config_fixture import config_local

from gate import runner as gate
from gate import red as comandos_rojo

# The first `import core` a suite process resolves, before any test package
# repairs `sys.path`: it must come from the tree under gate, never from the
# launcher environment. The child runs in a fresh interpreter, so no module
# cached by this process can mask the lookup.
PROBE = """\
import os
import sys
import unittest


class ProbeCoreOrigin(unittest.TestCase):
    def test_core_comes_from_the_tree(self):
        arbol = os.path.dirname(os.path.dirname(
            os.path.dirname(os.path.abspath(__file__))))
        try:
            import core
        except ImportError:
            primero = None
        else:
            primero = core.__file__
        self.assertTrue(
            primero is None or primero.startswith(arbol + os.sep),
            "suite imported core from outside the tree: %r" % (primero,))
        sys.path.insert(0, os.path.join(arbol, "scripts"))
        for nombre in [m for m in sys.modules
                       if m == "core" or m.startswith("core.")]:
            del sys.modules[nombre]
        import core as real
        self.assertEqual(real.ORIGEN, "arbol")
"""


@integracion
class GateHermeticTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp_plantilla = tempfile.TemporaryDirectory(prefix="gate-hermetico-plantilla-")
        repo = Path(cls.tmp_plantilla.name) / "repo"
        repo.mkdir()
        repo_base.ejecutar(repo, "init", "-q", "-b", "main")
        repo_base.escribir_config(
            repo, "[user]\n\temail = t@t\n\tname = t\n[core]\n\thooksPath = /dev/null\n")
        config_local(repo).write_text(
            'gate = "python3 -m unittest discover -s scripts/tests"\n'
            'junit = "reports/junit.xml"\n', encoding="utf-8")
        (repo / "scripts" / "core").mkdir(parents=True)
        (repo / "scripts" / "core" / "__init__.py").write_text(
            'ORIGEN = "arbol"\n', encoding="utf-8")
        (repo / "scripts" / "tests").mkdir(parents=True)
        (repo / "scripts" / "tests" / "test_probe.py").write_text(
            PROBE, encoding="utf-8")
        repo_base.ejecutar(repo, "add", ".")
        repo_base.ejecutar(repo, "commit", "-qm", "fixture")
        cls.tpl_repo = repo
        cls.tpl_head = repo_base.ejecutar(repo, "rev-parse", "HEAD")

    @classmethod
    def tearDownClass(cls):
        cls.tmp_plantilla.cleanup()

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(prefix="gate-hermetico-")
        self.addCleanup(self.tmp.cleanup)
        self.repo = Path(self.tmp.name) / "repo"
        repo_base.clonar(self.repo, origen=self.tpl_repo, sha=self.tpl_head)
        self.head = self.tpl_head

    def git_fixture(self, *args):
        """T1: git lo ejecuta el fixture; el test solo pide el resultado."""
        return self.git(*args)

    def git(self, *args):
        return subprocess.run(
            ["git", "-C", str(self.repo), *args],
            capture_output=True, text=True, check=True).stdout.strip()

    @lento("real git worktree: the gate builds the suite env and runs it")
    def test_suite_does_not_inherit_launcher_pythonpath(self):
        decoy = Path(self.tmp.name) / "decoy"
        (decoy / "core").mkdir(parents=True)
        (decoy / "core" / "__init__.py").write_text(
            'ORIGEN = "decoy"\n', encoding="utf-8")
        with patch.dict(os.environ, {"PYTHONPATH": str(decoy)}):
            comando, extra, _ = comandos_rojo.comando_rojo(
                str(self.repo), ["scripts/tests/test_probe.py"])
            self.assertEqual(extra, {"PYTHONPATH": "scripts/tests"})
            codigo, salida = gate._correr_en_temporal(
                str(self.repo), self.head, comando, extra_env=extra)
            self.assertEqual(codigo, 0, salida)
            vistos = {}
            real = gate._correr_en_temporal

            def espia(project, tip, comando, **kw):
                vistos["extra"] = dict(kw.get("extra_env") or {})
                return real(project, tip, comando, **kw)

            with patch.object(gate, "_correr_en_temporal",
                              side_effect=espia):
                with self.assertRaises(ValueError):
                    gate._gate_incremental(
                        str(self.repo), self.head, ["test_probe"],
                        base=self.head)
            self.assertEqual(vistos.get("extra"),
                             {"PYTHONPATH": "scripts/tests"})


if __name__ == "__main__":
    unittest.main()
