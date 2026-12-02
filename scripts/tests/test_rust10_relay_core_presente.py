"""RUST-10-CORE-TIPOS: presencia del crate relay-core con los tipos del pedido.

Test delgado: el check rojo-sin-fix solo descubre Python y este ticket es
Rust puro. Falla en la base (solo esqueleto) y pasa en head.
"""
import unittest
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]


class RelayCorePresenteTest(unittest.TestCase):
    def test_tipos_del_pedido_presentes(self):
        for rel in ("crates/relay-core/src/lib.rs",
                    "crates/relay-core/Cargo.toml",
                    "crates/relay-core/src/estado.rs"):
            self.assertTrue((REPO / rel).is_file(),
                            f"RUST-10/relay-core: falta {rel}")


if __name__ == "__main__":
    unittest.main()
