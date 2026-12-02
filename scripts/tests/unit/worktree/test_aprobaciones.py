import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

from worktree import approvals as aprobaciones
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

CANDADO_GLOBAL = True
HEAD = "a" * 40


class AprobacionesTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.base = Path(self.tmp.name)
        self.project = self.base / "app"
        self.project.mkdir()
        self.gestion = self.base / "gestion"
        config_local(self.project).write_text(
            f'gestion = "{self.gestion}"\nmerge_autoriza = ["po", "tecnica"]\n')

    def tearDown(self):
        self.tmp.cleanup()

    def add(self, por, sha=HEAD):
        path = self.gestion / ".sesiones/aprobaciones.jsonl"
        path.parent.mkdir(parents=True, exist_ok=True)
        with path.open("a") as f:
            f.write(json.dumps({"pr": 7, "sha": sha, "por": por}) + "\n")

    def test_exige_todas_las_firmas_sobre_el_head_exacto(self):
        self.add("po")
        with self.assertRaisesRegex(ValueError, "faltan aprobaciones tecnica"):
            aprobaciones.exigir(str(self.project), "inbox", 7, HEAD)
        self.add("tecnica")
        aprobaciones.exigir(str(self.project), "inbox", 7, HEAD)
        with self.assertRaisesRegex(ValueError, "HEAD"):
            aprobaciones.exigir(str(self.project), "inbox", 7, "b" * 40)

    def test_aprobar_deriva_firma_de_buzon_y_rechaza_identidad_ausente(self):
        with patch("inbox.launch_records", return_value=[{"project": str(self.project)}]), \
                patch("gestion.raiz_gestion", return_value=str(self.gestion)), \
                patch.dict(os.environ, {"AGENT_RELAY_BUZON": "PO"}):
            fila = aprobaciones.aprobar("inbox", 7, HEAD)
        self.assertEqual((fila["pr"], fila["sha"], fila["por"]), (7, HEAD, "po"))
        self.assertTrue(fila["fecha"])
        self.assertEqual(json.loads((self.gestion / ".sesiones/aprobaciones.jsonl").read_text()), fila)
        with patch.dict(os.environ, {"AGENT_RELAY_BUZON": "PM-tests"}):
            with self.assertRaisesRegex(ValueError, "AGENT_RELAY_BUZON"):
                aprobaciones.aprobar("inbox", 7, HEAD)

    def test_configuracion_ausente_requiere_po(self):
        config_local(self.project).unlink()
        self.assertEqual(aprobaciones.politica(str(self.project)), ["po"])
        with self.assertRaisesRegex(ValueError, "faltan aprobaciones po"):
            aprobaciones.exigir(str(self.project), "inbox", 7, HEAD)


class UiDeclaradaTest(unittest.TestCase):
    """MERGE-PREVIEW-DECLARADO: `ui` se declara una vez en `.scrum.toml`."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.project = base / "app"
        self.project.mkdir()
        self.gestion = base / "gestion"
        self.root = self.gestion / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        self.ticket = self.gestion / "epic-prueba" / "tickets" / "CON-UI.md"
        self.ticket.parent.mkdir(parents=True)
        (self.root / ".lanzar" / "PID.delivery").write_text(json.dumps({
            "id": "PID", "ticket": "CON-UI", "project": str(self.project),
            "gestion": str(self.gestion), "pr": 7, "pr_head": HEAD,
            "status": "delivered",
        }))

    def _config(self, extra=""):
        config_local(self.project).write_text(
            f'gestion = "{self.gestion}"\n'
            'merge_autoriza = ["po", "tecnica"]\n' + extra)

    def _cabecera(self, texto):
        self.ticket.write_text(f"# CON-UI\n\n{texto}\n**clase:** mejora\n")

    def _ui(self):
        return aprobaciones._ui_de_pr(str(self.root), 7)

    def test_ui_false_sin_preview_en_el_ticket_es_sin_ui(self):
        # Rojo sin el fix: el recibo sin clave `preview` se lee como UI (fail
        # closed) aunque el proyecto haya declarado `ui = false`.
        self._config("ui = false\n")
        self.assertIs(self._ui(), False)

    def test_ui_true_o_ausente_sigue_fail_closed(self):
        for extra in ("ui = true\n", ""):
            with self.subTest(extra=extra):
                self._config(extra)
                self.assertIs(self._ui(), True)

    def test_ticket_con_preview_si_vence_a_ui_false(self):
        self._config("ui = false\n")
        self._cabecera("preview: si")
        self.assertIs(self._ui(), True)

    def test_preview_si_tambien_se_lee_con_asteriscos_en_la_cabecera(self):
        self._config("ui = false\n")
        self._cabecera("**preview:** si")
        self.assertIs(self._ui(), True)

    def test_ui_invalido_se_rechaza_en_la_config(self):
        self._config("ui = 'quizas'\n")
        with self.assertRaisesRegex(ValueError, "ui"):
            self._ui()


if __name__ == "__main__":
    unittest.main()
