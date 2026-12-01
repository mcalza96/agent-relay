"""Candados de STALE-PG-ROOT: el adapter entrega su raíz y el núcleo no la adivina."""
import contextlib
import importlib.util
import io
import os
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

_TESTS = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
_SCRIPTS = os.path.dirname(_TESTS)

from integracion import salta_en_rapido  # noqa: E402
from worktree_fixture import lento  # noqa: E402

import harness  # noqa: E402
import sweep.stale_worktrees as sw  # noqa: E402
from worktree.state import ADAPTERS  # noqa: E402

def _cargar_wake():
    global wake
    _espec = importlib.util.spec_from_file_location(
        "wake_stale_pg_root", os.path.join(_SCRIPTS, "../adapters/opencode/wake.py"))
    wake = importlib.util.module_from_spec(_espec)
    sys.modules[_espec.name] = wake
    _espec.loader.exec_module(wake)


_cargar_wake()

RAIZ = os.path.join(tempfile.gettempdir(), "opencode")


@salta_en_rapido
class StalePgRootTest(unittest.TestCase):
    """El reap del barrido no puede depender de cuántos adapters haya registrados."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.repo = os.path.join(self.tmp.name, "repo")
        os.mkdir(self.repo)
        subprocess.run(["git", "init", "-q", "-b", "main"], cwd=self.repo, check=True,
                       capture_output=True)
        subprocess.run(["git", "-c", "user.email=a@b", "-c", "user.name=a", "commit", "-q",
                        "--allow-empty", "-m", "base"], cwd=self.repo, check=True,
                       capture_output=True)
        for parche in (
            mock.patch.object(wake._gestion(), "inbox_root",
                              return_value=os.path.join(self.tmp.name, "inbox")),
            mock.patch.object(wake._nucleo(), "log"),
            mock.patch.object(sw, "in_use", return_value=set()),
            mock.patch.object(sw, "ps", return_value=[]),  # nunca tocar postgres real
        ):
            parche.start()
            self.addCleanup(parche.stop)

    @lento('reap real: git init/worktree prune y adapters registrados de verdad')
    def test_reap_del_adapter_no_revienta_con_los_adapters_reales(self):
        self.assertEqual(harness.registrados(ADAPTERS), ["claude", "codex", "opencode"])
        lines = wake._reap(self.repo)
        self.assertIsInstance(lines, list)
        self.assertTrue(lines)

    @lento('reap real: git init/worktree prune con stop_postgres interceptado')
    def test_el_adapter_entrega_su_raiz_a_stop_postgres(self):
        llamadas = []

        def falso(pg_root, older, dry=False):
            llamadas.append((pg_root, older, dry))
            return ["would stop postgres /fake"]

        with mock.patch.object(sw, "stop_postgres", side_effect=falso):
            lines = wake._reap(self.repo, older=24.0)
        self.assertEqual(llamadas, [(RAIZ, 24.0, False)])
        self.assertIn("would stop postgres /fake", lines)

    @lento('CLI real: git init y reap --dry-run sin --pg-root')
    def test_sin_pg_root_no_hay_excepcion_y_no_toca_postgres(self):
        self.assertEqual(sw.stop_postgres(None, 24), [])
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(sw.main([self.repo, "--reap", "--dry-run"]), 0)


if __name__ == "__main__":
    unittest.main()
