import os
import subprocess
import sys
import tempfile
import unittest
from integracion import salta_en_rapido
from pathlib import Path

from dist import install  # noqa: E402
import cli.relay as relay
from worktree_fixture import lento  # noqa: E402

SKILL = str(Path(__file__).resolve().parents[4])
RELAY_PY = str(Path(__file__).resolve().parents[3] / "cli/relay.py")


def _proceso(*args, **kwargs):
    """T1: el subproceso lo lanza el helper, no el cuerpo del test."""
    return subprocess.run(*args, **kwargs)


@salta_en_rapido
@lento('subprocesos reales: relay -m y relay.py con symlink en temporal')
class RelayTest(unittest.TestCase):
    def test_help_expone_init(self):
        result = _proceso([sys.executable, "-m", "relay", "--help"],
                                cwd=Path(SKILL) / "scripts",
                                capture_output=True, text=True)
        self.assertEqual(result.returncode, 0)
        self.assertIn("init", result.stdout)

    def test_version(self):
        result = _proceso([sys.executable, "-m", "relay", "--version"],
                                cwd=Path(SKILL) / "scripts",
                                capture_output=True, text=True)
        self.assertEqual(result.returncode, 0)
        self.assertIn(relay.__version__, result.stdout)

    def test_relay_py_directo_responde_help(self):
        result = _proceso([RELAY_PY, "--help"], capture_output=True, text=True)
        self.assertEqual(result.returncode, 0)
        self.assertIn("init", result.stdout)

    def test_symlink_relay_responde_help(self):
        # Candado M-428: `relay` se invoca vía symlink en el PATH
        # (~/bin/relay -> repo/scripts/relay.py). El wrapper sh usaba
        # `dirname $0` y con symlink buscaba bin/scripts/relay.py (rc=2);
        # el .py ejecutable resuelve con Path(__file__).resolve().
        with tempfile.TemporaryDirectory() as temp:
            link = Path(temp) / "relay"
            link.symlink_to(RELAY_PY)
            result = _proceso([str(link), "--help"],
                                    capture_output=True, text=True)
            self.assertEqual(result.returncode, 0)
            self.assertIn("init", result.stdout)

    def test_init_deja_repo_operativo(self):
        with tempfile.TemporaryDirectory() as temp:
            rc = relay.main(["init", temp])
            self.assertEqual(rc, 0)
            self.assertEqual(install.install(Path(temp), check=True), [])
            for relative in install.entries():
                self.assertTrue((Path(temp) / relative).exists(), relative)

    def test_init_sin_ruta_usa_directorio_actual(self):
        with tempfile.TemporaryDirectory() as temp:
            cwd = os.getcwd()
            try:
                os.chdir(temp)
                self.assertEqual(relay.main(["init"]), 0)
            finally:
                os.chdir(cwd)
            self.assertEqual(install.install(Path(temp), check=True), [])

    def test_init_conflicto_sale_1(self):
        with tempfile.TemporaryDirectory() as temp:
            (Path(temp) / ".opencode" / "plugin").mkdir(parents=True)
            (Path(temp) / ".opencode" / "plugin" / "inbox.js").write_text("// ajeno\n")
            rc = relay.main(["init", temp])
            self.assertEqual(rc, 1)
            self.assertEqual(install.install(Path(temp), check=True),
                             [".opencode/plugin/inbox.js"])


if __name__ == "__main__":
    unittest.main()
