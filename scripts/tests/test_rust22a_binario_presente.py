"""RUST-22A-BINARIO-INSTALADO: instalación del binario y su resolución (falla en base)."""
import unittest
from pathlib import Path
REPO = Path(__file__).resolve().parents[2]
class BinarioPresenteTest(unittest.TestCase):
    def test_instalacion_presente(self):
        sync = (REPO / "scripts/sweep/skill_sync.py").read_text()
        puente = (REPO / "scripts/core/rust_puente.py").read_text()
        self.assertIn('"cargo", "build", "--release"', sync)
        self.assertIn('"bin" / "relay"', sync)
        self.assertIn("installation.skill_dir()", puente)
        # SKILL-BIN-SUCIO: the published binary never dirties the skill status.
        self.assertIn("/bin/",
                      (REPO / ".gitignore").read_text(encoding="utf-8").splitlines())
if __name__ == "__main__":
    unittest.main()
