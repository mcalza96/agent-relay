"""APROBACIONES: restored RUST-61 R4 pins (the rest maps to Rust).

`test_aprobar_deriva_firma_de_buzon_y_rechaza_identidad_ausente` pins the
`aprobar` wiring (mailbox identity, one row with `fecha`, unknown mailbox
refusal); `test_preview_si_tambien_se_lee_con_asteriscos_en_la_cabecera`
pins the markdown header parse. Both reach the binary, hence the markers.
The decision halves live in `crates/relay-engine/tests/firmar.rs`.
"""
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

import tests  # noqa: E402,F401 — guard de protocolo y el aislamiento
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402
from worktree import approvals as aprobaciones  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

CANDADO_GLOBAL = True
HEAD = "a" * 40


@integracion
@lento('reaches the binary: aprobar/exigir decide in request.approve/sign')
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


@integracion
@lento('reaches the binary: _ui_de_pr decides in request.ui')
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

    def test_preview_si_tambien_se_lee_con_asteriscos_en_la_cabecera(self):
        self._config("ui = false\n")
        self._cabecera("**preview:** si")
        self.assertIs(self._ui(), True)


if __name__ == "__main__":
    unittest.main()
