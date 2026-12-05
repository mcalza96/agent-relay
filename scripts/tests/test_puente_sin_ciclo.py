"""PUENTE-SIN-CICLO: a bridge call nested past the cap fails instead of spawning (fails on base)."""
import os
import unittest
from unittest import mock

from core import rust_puente


class PuenteSinCicloTest(unittest.TestCase):
    def test_profundidad_maxima_no_lanza(self):
        with mock.patch.dict(os.environ, {"AGENT_RELAY_PUENTE_PROF": "6"}), \
                mock.patch.object(rust_puente, "_ejecutar") as ejecutar:
            with self.assertRaisesRegex(RuntimeError, "bridge recursion"):
                rust_puente.llamar("op-sin-doble", {})
        ejecutar.assert_not_called()

    def test_hijo_recibe_profundidad_mas_uno(self):
        salida = mock.Mock(stdout="{}", stderr="", returncode=0)
        with mock.patch.dict(os.environ, {"AGENT_RELAY_PUENTE_PROF": "2"}), \
                mock.patch.object(rust_puente, "_binario", return_value="relay"), \
                mock.patch.object(rust_puente, "_ejecutar", return_value=salida) as ejecutar:
            rust_puente.llamar("op-sin-doble", {})
        self.assertEqual(ejecutar.call_args.kwargs["env"]["AGENT_RELAY_PUENTE_PROF"], "3")


if __name__ == "__main__":
    unittest.main()
