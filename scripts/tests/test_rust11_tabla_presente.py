"""RUST-11-CORE-TABLA: presencia de la tabla pura (falla en base)."""
import unittest
from pathlib import Path
REPO = Path(__file__).resolve().parents[2]
class TablaPresenteTest(unittest.TestCase):
    def test_aplicar_presente(self):
        r = REPO / "crates/relay-core/src/transicion.rs"
        self.assertTrue(r.is_file(), "falta transicion.rs")
        self.assertIn("fn aplicar", r.read_text(), "falta fn aplicar")
if __name__ == "__main__":
    unittest.main()
