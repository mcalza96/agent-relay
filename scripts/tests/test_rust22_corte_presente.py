"""RUST-22: el registro proyecta el recibo (patrón RUST-10-R3)."""
import unittest
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]


class ProyectorPresenteTest(unittest.TestCase):
    def test_proyector_de_recibos_presente(self):
        fuente = REPO / "crates/relay-log/src/proyectar_recibo.rs"
        self.assertTrue(fuente.is_file(), "RUST-22: falta proyectar_recibo.rs")
        self.assertIn("fn proyectar_recibo", fuente.read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
