"""RUST-21-IMPORTADOR: presencia del importador (falla en base)."""
import unittest
from pathlib import Path
REPO = Path(__file__).resolve().parents[2]
class ImportarPresenteTest(unittest.TestCase):
    def test_importar_presente(self):
        r = REPO / "crates/relay-log/src/importar.rs"
        self.assertTrue(r.is_file(), "falta importar.rs")
        self.assertIn("fn importar", r.read_text(), "falta fn importar")
if __name__ == "__main__":
    unittest.main()
