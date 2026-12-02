"""RUST-12-CONFIG: presencia del lint M-79 (falla en base)."""
import unittest
from pathlib import Path
REPO = Path(__file__).resolve().parents[2]
class ConfigPresenteTest(unittest.TestCase):
    def test_lint_presente(self):
        self.assertTrue((REPO / "deny.toml").is_file(), "falta deny.toml")
        texto = (REPO / "Cargo.toml").read_text()
        self.assertIn("[workspace.lints.clippy]", texto)
if __name__ == "__main__":
    unittest.main()
