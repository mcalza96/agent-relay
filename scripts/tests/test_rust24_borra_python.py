"""RUST-24: tabla como dato y chequeo en register_pr (patrón RUST-10-R3)."""
import unittest
import json
from pathlib import Path
REPO = Path(__file__).resolve().parents[2]
class BorraPythonPresenteTest(unittest.TestCase):
    def test_tabla_dato_y_chequeo(self):
        datos = json.loads((REPO / "scripts/worktree/tabla_legado_destino.json").read_text())
        self.assertTrue(datos["filas"])
        fuente = (REPO / "scripts/worktree/register.py").read_text()
        self.assertIn("_exigir_frontera(entry[\"project\"], main", fuente)
        self.assertIn("candados_ok, entry, observado[\"archivos_diff\"])", fuente)
        modulo = (REPO / "scripts/worktree/pr_boundary.py").read_text()
        self.assertIn("def _exigir_borra_python", modulo)
if __name__ == "__main__":
    unittest.main()
