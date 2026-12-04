"""RUST-24 → NETO-PYTHON-REGISTRO: el chequeo vive en register_pr (patrón RUST-10-R3)."""
import unittest
from pathlib import Path
REPO = Path(__file__).resolve().parents[2]
class BorraPythonPresenteTest(unittest.TestCase):
    def test_chequeo_de_neto_en_register(self):
        fuente = (REPO / "scripts/worktree/register.py").read_text()
        self.assertIn("_archivos_y_borra(entry, entry[\"project\"]", fuente)
        self.assertIn("_exigir_frontera(entry[\"project\"], main", fuente)
        modulo = (REPO / "scripts/worktree/pr_boundary.py").read_text()
        self.assertIn("def _exigir_neto_python", modulo)
        self.assertNotIn("queda como puente:", modulo)
if __name__ == "__main__":
    unittest.main()
