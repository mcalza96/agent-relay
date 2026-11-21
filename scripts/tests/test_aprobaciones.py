import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from dw import aprobaciones

CANDADO_GLOBAL = True
HEAD = "a" * 40


class AprobacionesTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.base = Path(self.tmp.name)
        self.project = self.base / "app"
        self.project.mkdir()
        self.gestion = self.base / "gestion"
        (self.project / ".scrum.toml").write_text(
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
        (self.project / ".scrum.toml").unlink()
        self.assertEqual(aprobaciones.politica(str(self.project)), ["po"])
        with self.assertRaisesRegex(ValueError, "faltan aprobaciones po"):
            aprobaciones.exigir(str(self.project), "inbox", 7, HEAD)


if __name__ == "__main__":
    unittest.main()
