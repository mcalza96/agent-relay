"""BUZON-RELAY-SESION: el plugin pasa su sesión al leer el buzón.

Rojo sin el fix: el `register.ts` de la base no entrega `AGENT_RELAY_SESION`
ni `AGENT_RELAY_BUZON` al `inbox read`. Con esas variables el núcleo resuelve
la sesión registrada (rc=0); sin ellas cae en «sesión no registrada» (rc=1).
"""
import contextlib
import importlib
import io
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import core.session_archive as archivo_sesiones  # noqa: E402
import harness  # noqa: E402
import cli.relay as relay  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

RAIZ = Path(__file__).resolve().parents[4]
REGISTRO_TS = RAIZ / "adapters/claude/buzon-relay/hooks/register.ts"
SESION = "ses_buzon_relay"
BUZON = "PM-buzon-relay"
_ROLES = ('[roles.po]\nbuzon = "PO"\n'
          '[roles.tecnica]\nbuzon = "claude"\n')


class BuzonRelaySesionTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.repo = base / "repo"
        self.gestion = base / "gestion"
        (self.repo / ".agent-relay").mkdir(parents=True, exist_ok=True)
        (self.gestion / "inbox").mkdir(parents=True)
        config_local(self.repo).write_text(
            f'gestion = "{self.gestion}"\ngate = "gate de prueba"\n',
            encoding="utf-8")
        (self.repo / ".agent-relay" / "proyecto.toml").write_text(
            _ROLES, encoding="utf-8")
        relay.generar(self.repo)
        self.hash = relay.hash_archivos(self.repo)
        archivo_sesiones.registrar(
            str(self.gestion), rol="dev", hash=self.hash,
            buzon=BUZON, sesion=SESION)
        self.addCleanup(mock.patch.stopall)

    def _inbox_read(self, entorno):
        """Corre `relay inbox read` con ese entorno; devuelve (rc, argv, error)."""
        modulo = mock.Mock()
        vistos = []
        modulo.main.side_effect = lambda argv: vistos.append(argv) or 0
        error = io.StringIO()
        with mock.patch.dict(os.environ, entorno, clear=True), \
             mock.patch.object(os, "getcwd", return_value=str(self.repo)), \
             mock.patch.object(harness, "sesion_actual", return_value=None), \
             mock.patch.object(relay.skill_al_dia, "verificar", return_value=None), \
             mock.patch.object(importlib, "import_module", return_value=modulo):
            with contextlib.redirect_stderr(error):
                rc = relay.main(["inbox", "read", str(self.gestion / "inbox"), BUZON])
        return rc, vistos, error.getvalue()

    def test_sesion_registrada_solo_con_el_env_del_plugin(self):
        # El símbolo del PR: el plugin entrega al delegado las dos variables.
        codigo = REGISTRO_TS.read_text(encoding="utf-8")
        self.assertTrue(
            "AGENT_RELAY_SESION" in codigo and "AGENT_RELAY_BUZON" in codigo,
            "register.ts no entrega AGENT_RELAY_SESION/AGENT_RELAY_BUZON al inbox read")

        # Con el entorno que el plugin pasa, el núcleo resuelve la sesión.
        rc, vistos, error = self._inbox_read({
            "AGENT_RELAY_SESION": SESION, "AGENT_RELAY_BUZON": BUZON})
        self.assertEqual((rc, error), (0, ""))
        self.assertEqual(len(vistos), 1)
        self.assertEqual(vistos[0][:2], ["read", str(self.gestion / "inbox")])

        # Sin ese entorno, la misma sesión registrada no se resuelve.
        rc, vistos, error = self._inbox_read({})
        self.assertEqual(rc, 1)
        self.assertEqual(vistos, [])
        self.assertIn("sesión no registrada", error)


if __name__ == "__main__":
    unittest.main()
