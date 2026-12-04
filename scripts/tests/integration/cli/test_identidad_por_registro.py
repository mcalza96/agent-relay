"""IDENTIDAD-POR-REGISTRO: `relay quien` y el hook resuelven carpeta y buzón con una sola primitiva."""
import contextlib
import io
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import messaging.mailbox as inbox
import cli.relay as relay
from integracion import integracion
from worktree_fixture import lento  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único


def _checkout_con_gestion(tmp):
    """Checkout git con su gestión hermana declarada en .scrum.toml (ruta absoluta)."""
    app, gest = os.path.join(tmp, "app"), os.path.join(tmp, "app-gestion")
    for d in (app, os.path.join(gest, "inbox")):
        os.makedirs(d)
    subprocess.run(["git", "init", "-q", app], check=True, capture_output=True)
    config_local(app).write_text(f'gestion = "{gest}"\n', encoding="utf-8")
    return app, os.path.join(gest, "inbox")


def _corre(main, argv, stdin=""):
    salida, error = io.StringIO(), io.StringIO()
    with mock.patch("sys.stdin", io.StringIO(stdin)), \
            contextlib.redirect_stdout(salida), contextlib.redirect_stderr(error):
        rc = main(argv)
    return rc, salida.getvalue(), error.getvalue()


@integracion  # git init y git rev-parse reales (protocolo-tests)
class IdentidadPorRegistroTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.app, self.inbox = _checkout_con_gestion(self.tmp)
        env = {k: v for k, v in os.environ.items()
               if k not in ("AGENT_RELAY_BUZON", "SCRUM_GESTION", "GESTION")}
        patcher = mock.patch.dict(os.environ, env, clear=True)
        patcher.start()
        self.addCleanup(patcher.stop)
        cwd0 = os.getcwd()
        self.addCleanup(os.chdir, cwd0)

    def _quien(self, *extra, cwd=None):
        rc, out, err = _corre(relay.main, ["quien", cwd or self.app, *extra])
        return rc, (json.loads(out) if out.strip() else None), err

    @lento('git init y git rev-parse reales en repositorio temporal')
    def test_quien_devuelve_la_carpeta_de_la_gestion_hermana(self):
        rc, datos, _ = self._quien()
        self.assertEqual(rc, 0)
        self.assertEqual(datos, {"inbox": self.inbox, "buzon": None})

    @lento('git init y git rev-parse reales en repositorio temporal')
    def test_quien_con_sesion_registrada_devuelve_su_buzon(self):
        Path(self.inbox, ".pm-sessions.json").write_text(
            json.dumps({"PM-ui": {"id": "ses_abc", "harness": "claude"}}), encoding="utf-8")
        rc, datos, _ = self._quien("--sesion", "ses_abc")
        self.assertEqual((rc, datos["buzon"]), (0, "PM-ui"))
        _, otra, _ = self._quien("--sesion", "ses_otra")
        self.assertIsNone(otra["buzon"])

    @lento('git init y git rev-parse reales en repositorio temporal')
    def test_quien_con_la_variable_de_buzon_como_respaldo(self):
        with mock.patch.dict(os.environ, {"AGENT_RELAY_BUZON": "PM-env"}):
            _, datos, _ = self._quien()
        self.assertEqual(datos["buzon"], "PM-env")

    @lento('git init y git rev-parse reales en repositorio temporal')
    def test_quien_sin_gestion_falla_sin_inventar_ruta(self):
        suelto = os.path.join(self.tmp, "suelto")
        os.makedirs(suelto)
        rc, datos, err = self._quien(cwd=suelto)
        self.assertNotEqual(rc, 0)
        self.assertIsNone(datos)
        self.assertIn("relay quien", err)

    @lento('git init y git rev-parse reales en repositorio temporal')
    def test_hook_sin_raiz_imprime_lo_mismo_que_con_raiz_explicita(self):
        inbox.send(self.inbox, "PM-a", "PO", "[aviso] hay un mensaje nuevo")
        evento = json.dumps({"hook_event_name": "UserPromptSubmit", "session_id": "ses_x"})
        with mock.patch.dict(os.environ, {"AGENT_RELAY_BUZON": "PM-a"}):
            explicito = _corre(inbox.main, ["hook", self.inbox], evento)
            os.chdir(self.app)
            sin_raiz = _corre(inbox.main, ["hook"], evento)
        self.assertEqual(explicito[0], 0)
        self.assertIn("PM-a: 1 sin leer", explicito[1])
        self.assertEqual(sin_raiz[:2], explicito[:2])  # stdout y código; stderr trae avisos de config

    @lento('git init y git rev-parse reales en repositorio temporal')
    def test_hook_sin_raiz_toma_el_session_id_del_stdin(self):
        Path(self.inbox, ".pm-sessions.json").write_text(
            json.dumps({"PM-a": {"id": "ses_x", "harness": "claude"}}), encoding="utf-8")
        inbox.send(self.inbox, "PM-a", "PO", "[aviso] hay un mensaje nuevo")
        os.chdir(self.app)
        rc, out, _ = _corre(inbox.main, ["hook"], json.dumps({"session_id": "ses_x"}))
        self.assertEqual(rc, 0)
        self.assertIn("PM-a: 1 sin leer", out)


if __name__ == "__main__":
    unittest.main()
