"""Candados del flujo único: aprobar registra identidad y mergear exige el mismo HEAD."""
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
HEAD_A = "a" * 40
HEAD_B = "b" * 40


class FlujoAprobacionCanonicoTest(unittest.TestCase):
    def test_firmas_del_buzon_quedan_separadas_y_no_autorizan_otro_sha(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            project = base / "app"
            project.mkdir()
            gestion = base / "gestion"
            (project / ".scrum.toml").write_text(
                f'gestion = "{gestion}"\nmerge_autoriza = ["po", "tecnica"]\n')
            records = [{"project": str(project)}]
            with patch("inbox.launch_records", return_value=records), \
                    patch("gestion.raiz_gestion", return_value=str(gestion)), \
                    patch.dict(os.environ, {"AGENT_RELAY_BUZON": "PO"}):
                aprobaciones.aprobar("inbox", 3, HEAD_A)
            with patch("inbox.launch_records", return_value=records), \
                    patch("gestion.raiz_gestion", return_value=str(gestion)), \
                    patch.dict(os.environ, {"AGENT_RELAY_BUZON": "claude"}):
                aprobaciones.aprobar("inbox", 3, HEAD_A)
            filas = [json.loads(line) for line in
                     (gestion / ".sesiones/aprobaciones.jsonl").read_text().splitlines()]
            self.assertEqual([fila["por"] for fila in filas], ["po", "tecnica"])
            aprobaciones.exigir(str(project), "inbox", 3, HEAD_A)
            with self.assertRaisesRegex(ValueError, "HEAD"):
                aprobaciones.exigir(str(project), "inbox", 3, HEAD_B)


if __name__ == "__main__":
    unittest.main()
