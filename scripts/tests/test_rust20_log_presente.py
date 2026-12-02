"""RUST-20-LOG: presencia del registro de eventos (falla en base)."""
import unittest
from pathlib import Path
REPO = Path(__file__).resolve().parents[2]
class LogPresenteTest(unittest.TestCase):
    def test_registrar_presente(self):
        r = REPO / "crates/relay-log/src/registrar.rs"
        self.assertTrue(r.is_file(), "falta registrar.rs")
        self.assertIn("fn registrar", r.read_text(), "falta fn registrar")
if __name__ == "__main__":
    unittest.main()
