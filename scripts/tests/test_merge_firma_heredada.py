"""Candados de MERGE-FIRMA-HEREDADA: una firma mergea si la PR ya cumple.

Opción (a) del dueño (M-3282): en `aprobar` basta `_cumple(...)` más la
guarda `_pedidos_de_pr` (entrega `delivered`); se borra `not ya_cumplia`.
"""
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
H0 = "a" * 40
H1 = "b" * 40


class MergeFirmaHeredadaTest(unittest.TestCase):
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

    def _fila(self, por, sha):
        path = self.gestion / ".sesiones/aprobaciones.jsonl"
        path.parent.mkdir(parents=True, exist_ok=True)
        with path.open("a", encoding="utf-8") as f:
            f.write(json.dumps({"pr": 7, "sha": sha, "por": por}) + "\n")

    def _aprobar(self, buzon, sha, pedidos):
        with patch("inbox.launch_records", return_value=[{"project": str(self.project)}]), \
                patch("gestion.raiz_gestion", return_value=str(self.gestion)), \
                patch.object(aprobaciones, "_ui_de_pr", return_value=True), \
                patch("dw.registro._pedidos_de_pr", return_value=pedidos), \
                patch("dw.cierre.mergear") as mergear, \
                patch.dict(os.environ, {"AGENT_RELAY_BUZON": buzon}):
            fila = aprobaciones.aprobar("inbox", 7, sha)
        return fila, mergear

    def test_firma_nueva_sobre_head_que_ya_cumplia_por_herencia_mergea(self):
        # H0 firma tecnica; H1 mismo patch-id + po exacta: la política ya se
        # cumplía para H1 antes de la firma nueva (rojo sin el fix).
        self._fila("tecnica", H0)
        self._fila("po", H1)
        with patch.object(aprobaciones, "_patch_id", side_effect=lambda _p, s: "PID"):
            fila, mergear = self._aprobar("claude", H1, ["pedido-1"])
        mergear.assert_called_once()
        self.assertEqual(mergear.call_args.kwargs.get("head"), H1)
        self.assertEqual(fila.get("merge_auto", {}).get("estado"), "mergeado")

    def test_firma_sobre_pr_sin_entrega_delivered_no_mergea(self):
        self._fila("tecnica", H0)
        self._fila("po", H1)
        with patch.object(aprobaciones, "_patch_id", side_effect=lambda _p, s: "PID"):
            _, mergear = self._aprobar("claude", H1, [])
        mergear.assert_not_called()

    def test_firma_que_no_completa_la_politica_no_mergea(self):
        self._fila("po", H1)
        with patch.object(aprobaciones, "_patch_id", side_effect=lambda _p, s: f"PID-{s[:4]}"):
            _, mergear = self._aprobar("PO", H1, ["pedido-1"])
        mergear.assert_not_called()


if __name__ == "__main__":
    unittest.main()
