"""GATE-TOPE-PUENTE: el puente al binario no corta un gate antes de su tope.

`correr.ejecutar` corre la selección o la suite con su propio `tope_s`; el
puente la llamaba con 60 s fijos y todo gate más largo terminaba en `error`
(G-2767, 2026-12-04)."""
import json
import subprocess
import sys
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[3]))

from core import rust_puente  # noqa: E402
from gate import runner  # noqa: E402


class TopePuenteTest(unittest.TestCase):
    def test_correr_con_tope_pasa_el_tope_al_puente(self):
        vistos = []

        def ejecutar(argv, *, timeout):
            vistos.append(timeout)
            return subprocess.CompletedProcess(argv, 0, json.dumps({"codigo": 0, "salida": "ok"}), "")

        with mock.patch.object(rust_puente, "_binario", return_value=Path("/bin/relay")), \
                mock.patch.object(rust_puente, "_ejecutar", side_effect=ejecutar):
            self.assertEqual(runner._correr_con_tope(["true"], "/tmp", {}, 900), (0, "ok"))
        self.assertEqual(len(vistos), 1)
        self.assertGreater(vistos[0], 900)

    def test_otras_llamadas_siguen_con_60(self):
        vistos = []

        def ejecutar(argv, *, timeout):
            vistos.append(timeout)
            return subprocess.CompletedProcess(argv, 0, "{}", "")

        with mock.patch.object(rust_puente, "_binario", return_value=Path("/bin/relay")), \
                mock.patch.object(rust_puente, "_ejecutar", side_effect=ejecutar):
            rust_puente.llamar("gate", {"op": "x"})
        self.assertEqual(vistos, [60])


if __name__ == "__main__":
    unittest.main()
