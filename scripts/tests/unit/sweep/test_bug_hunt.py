"""Port contract kept from the retired hunt job tests (RUST-56).

The daily hunt moved to `relay_engine::caza`; this one assertion has no Rust
subject (it exercises the Python harness port), so it stays here.
"""
import os
import tempfile
import unittest

import harness as puerto


class PerfilNoSoportado(unittest.TestCase):
    """The generic port fails closed with a double adapter."""

    def test_unsupported_profile_fails_closed_without_queueing(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        root = os.path.join(temporal.name, "inbox")
        os.makedirs(os.path.join(root, ".lanzar"))

        class Doble(puerto.Harness):
            CAPACIDADES = frozenset({puerto.LANZAR})

            def lanzar(self, pedido):
                return super().lanzar(pedido)

        with self.assertRaises(puerto.NoSoportado):
            Doble(root).lanzar({"perfil": puerto.SOLO_LECTURA, "titulo": "x"})
        self.assertEqual(os.listdir(os.path.join(root, ".lanzar")), [])


if __name__ == "__main__":
    unittest.main()
