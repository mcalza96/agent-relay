"""PUENTE-MAS-NUEVO: a stale build in a shared checkout must not shadow the install.

2026-12-08: `agent-relay/target/debug/relay` (18:09) shadowed the skill's
`bin/relay` (18:54, with OBLIGATIONS-ONE-STORE), so the PMs' messages opened
no obligation. The newest existing candidate wins; AGENT_RELAY_BIN, when set,
is used as given.
"""
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from core import rust_puente


class PuenteMasNuevoTest(unittest.TestCase):
    def _binarios(self, tmp):
        tmp = Path(tmp).resolve()
        repo = tmp / "repo"
        skill = tmp / "skill"
        viejo = repo / "target" / "debug" / "relay"
        nuevo = skill / "bin" / "relay"
        for ruta, mtime in ((viejo, 1_000), (nuevo, 2_000)):
            ruta.parent.mkdir(parents=True)
            ruta.write_text("bin\n", encoding="utf-8")
            os.utime(ruta, (mtime, mtime))
        return repo, skill, viejo, nuevo

    def _resolver(self, repo, skill, env):
        falso = repo / "scripts" / "core" / "rust_puente.py"
        with mock.patch.object(rust_puente, "__file__", str(falso)), \
             mock.patch.object(rust_puente.installation, "skill_dir", return_value=str(skill)), \
             mock.patch.dict(os.environ, env, clear=False):
            if not env:
                os.environ.pop("AGENT_RELAY_BIN", None)
            b = rust_puente._binario()
            return b.resolve() if b else b

    def test_the_newest_binary_wins_over_a_stale_checkout_build(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo, skill, viejo, nuevo = self._binarios(tmp)
            with mock.patch.dict(os.environ, {}, clear=False):
                self.assertEqual(self._resolver(repo, skill, {}), nuevo)
            os.utime(viejo, (3_000, 3_000))
            with mock.patch.dict(os.environ, {}, clear=False):
                self.assertEqual(self._resolver(repo, skill, {}), viejo)

    def test_an_explicit_binary_is_used_as_given(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo, skill, viejo, _ = self._binarios(tmp)
            self.assertEqual(self._resolver(repo, skill, {"AGENT_RELAY_BIN": str(viejo)}), viejo)


if __name__ == "__main__":
    unittest.main()
