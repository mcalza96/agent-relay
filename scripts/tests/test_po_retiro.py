"""PO-RETIRO: la config del rol vive en la gestión; despertar no crea sesión para claude.

Candados del ticket:
- Rojo sin el fix: con `base=None` y un cwd ajeno, `roles.po()` resuelve desde
  la gestión simulada por `SCRUM_GESTION`, no desde el cwd (sin el fix da "PO").
- El despertar de un buzón que opencode no gestiona (`claude` lo atiende el
  plugin buzon-relay) no crea ni levanta sesión opencode: con dobles, ni el
  alta de `pm_sessions` ni el envío al harness son llamados.

Sin procesos reales: SQLite en temporal, buzón temporal y dobles.
"""
import os
import sqlite3
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))
sys.path.insert(0, os.path.join(HERE, "../../adapters/opencode"))

import inbox  # noqa: E402
import pm_sessions  # noqa: E402
import roles  # noqa: E402
import wake  # noqa: E402

ESQUEMA = (
    "create table session_v2 (id text, parent_id text, title text, directory text,"
    " time_archived int, time_busy int, time_idle int, time_created int);"
    "create table session_message (session_id text, type text, time_created int, data text);"
)


class ResolucionDesdeGestionTest(unittest.TestCase):
    def test_base_none_ignora_cwd_y_lee_la_gestion(self):
        with tempfile.TemporaryDirectory() as tmp:
            gestion = os.path.join(tmp, "gestion")
            os.makedirs(os.path.join(gestion, ".agent-relay"))
            with open(os.path.join(gestion, ".agent-relay", "proyecto.toml"),
                      "w", encoding="utf-8") as f:
                f.write('[roles.po]\nbuzon = "claude"\n')
            cwd_ajeno = os.path.join(tmp, "cwd-ajeno")
            os.makedirs(cwd_ajeno)
            cwd_original = os.getcwd()
            try:
                os.chdir(cwd_ajeno)
                with mock.patch.dict(os.environ, {"SCRUM_GESTION": gestion}):
                    self.assertEqual(roles.po(), "claude")
                    self.assertEqual(roles.tecnica(), "claude")
            finally:
                os.chdir(cwd_original)


class DespertarClaudeTest(unittest.TestCase):
    def test_despertar_no_crea_ni_levanta_sesion_opencode(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = os.path.join(tmp, "inbox")
            os.makedirs(root)
            db_path = os.path.join(tmp, "opencode.db")
            db = sqlite3.connect(db_path)
            db.executescript(ESQUEMA)
            db.commit()
            db.close()
            inbox.send(root, "claude", "PO", "[encargo] sin sesión de opencode")

            alta = mock.Mock()          # pm_sessions.configure: crear sesión
            enviar = mock.Mock()        # send_prompt: abrir un turno en opencode
            with mock.patch.object(roles, "po", return_value="claude"), \
                    mock.patch.object(pm_sessions, "configure", alta), \
                    mock.patch.object(wake, "DB", db_path), \
                    mock.patch.object(wake, "_opencode",
                                      side_effect=AssertionError("no invocar opencode")):
                decision = wake._run(root, "claude", send=enviar)

            alta.assert_not_called()
            enviar.assert_not_called()
            self.assertIn("skipped", decision)
            self.assertFalse(os.path.exists(os.path.join(root, pm_sessions.REGISTRY)),
                             "el despertar no registra una sesión opencode para claude")


if __name__ == "__main__":
    unittest.main()
