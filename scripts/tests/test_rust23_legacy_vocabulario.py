"""RUST-23: el test legacy fija el vocabulario real (patrón RUST-10-R3)."""
import unittest
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]


class LegacyVocabularioTest(unittest.TestCase):
    def test_vocabulario_real_fijado(self):
        tabla = (REPO / "crates/relay-core/tests/legacy.rs").read_text(encoding="utf-8")
        for status in ("pending", "launching", "uncertain", "entregado",
                       "integrado", "excepcion", "cerrado", "dropped"):
            self.assertIn(f'"{status}"', tabla, f"RUST-23: falta {status}")


if __name__ == "__main__":
    unittest.main()
