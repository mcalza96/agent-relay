import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from dw import aprobaciones
from dw import cierre


class AprobacionesTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.project = Path(self.temp.name) / "app"
        self.project.mkdir()
        self.gestion = Path(self.temp.name) / "gestion"
        (self.project / ".scrum.toml").write_text(f'gestion = "{self.gestion}"\n')
        self.head = "a" * 40

    def tearDown(self):
        self.temp.cleanup()

    def aprobar_fila(self, por, sha=None):
        sesiones = self.gestion / ".sesiones"
        sesiones.mkdir(parents=True, exist_ok=True)
        with (sesiones / "aprobaciones.jsonl").open("a") as f:
            f.write(json.dumps({"pr": 7, "sha": sha or self.head, "por": por}) + "\n")

    def test_tecnica_acepta_aprobacion_claude_del_head(self):
        (self.project / ".scrum.toml").write_text(
            f'gestion = "{self.gestion}"\nmerge_autoriza = "tecnica"\n')
        self.aprobar_fila("claude")
        aprobaciones.exigir(str(self.project), "inbox", 7, self.head)

    def test_tecnica_tambien_acepta_aprobacion_del_dueno(self):
        (self.project / ".scrum.toml").write_text(
            f'gestion = "{self.gestion}"\nmerge_autoriza = "tecnica"\n')
        self.aprobar_fila("dueño")
        aprobaciones.exigir(str(self.project), "inbox", 7, self.head)

    def test_tecnica_rechaza_sin_aprobacion_y_nombra_comando(self):
        (self.project / ".scrum.toml").write_text(
            f'gestion = "{self.gestion}"\nmerge_autoriza = "tecnica"\n')
        with self.assertRaisesRegex(ValueError, "dev_worktree.py aprobar.*--sha"):
            aprobaciones.exigir(str(self.project), "inbox", 7, self.head)

    def test_aprobacion_de_otro_sha_no_autoriza(self):
        (self.project / ".scrum.toml").write_text(
            f'gestion = "{self.gestion}"\nmerge_autoriza = "tecnica"\n')
        self.aprobar_fila("claude", "b" * 40)
        with self.assertRaisesRegex(ValueError, "falta aprobación"):
            aprobaciones.exigir(str(self.project), "inbox", 7, self.head)

    def test_dueno_rechaza_solo_aprobacion_claude(self):
        self.aprobar_fila("claude")
        with self.assertRaisesRegex(ValueError, "falta aprobación dueño"):
            aprobaciones.exigir(str(self.project), "inbox", 7, self.head)

    def test_sin_clave_aplica_politica_dueno(self):
        self.assertEqual(aprobaciones.politica(str(self.project)), "dueño")
        self.aprobar_fila("dueño")
        aprobaciones.exigir(str(self.project), "inbox", 7, self.head)

    def test_aprobar_registra_fecha_y_campos_en_jsonl(self):
        entry = {"project": str(self.project)}
        with patch("inbox.launch_records", return_value=[entry]):
            fila = aprobaciones.aprobar("inbox", 7, self.head, "claude", "revisado")
        guardada = json.loads((self.gestion / ".sesiones/aprobaciones.jsonl").read_text())
        self.assertEqual({k: guardada[k] for k in ("pr", "sha", "por", "nota")},
                         {"pr": 7, "sha": self.head, "por": "claude", "nota": "revisado"})
        self.assertTrue(guardada["fecha"])
        self.assertEqual(fila, guardada)

    def test_merge_pr_exige_aprobacion_del_head_que_entrega_head(self):
        with patch("pr_watch._gh", return_value='{"state":"OPEN"}'), \
             patch.object(cierre, "_exigir_aprobacion", side_effect=ValueError("sin aprobación")) as exigir:
            with self.assertRaisesRegex(ValueError, "sin aprobación"):
                cierre._merge_pr(str(self.project), 7, lambda: self.head,
                                 post_merge={"root": "inbox"})
        exigir.assert_called_once_with(str(self.project), "inbox", 7, self.head)
