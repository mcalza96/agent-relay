"""CUOTA-AGOTADA: candados del adapter sobre la hora de reanudación y el texto del proveedor.

(RUST-54 R3: the quota decisions — one mark and notice, skip while live,
requeue exactly the marked sessions — moved to the engine and are pinned by
`crates/relay-engine/tests/despertar.rs`.)

Sin binarios reales: los adapters se cargan por ruta y reciben dobles
(`home`/`correr`, `db_path`/`ejecutar`). La salida de los proveedor es texto
falso; el núcleo nunca la interpreta.
"""
import datetime
import os
import sys
import tempfile
import unittest
from pathlib import Path

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import harness as puerto  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
from core.paths import script  # noqa: E402 -- fuente real del módulo movido

ADAPTERS = os.path.normpath(os.path.join(HERE, "..", "..", "adapters"))
UTC = datetime.timezone.utc
SALIDA_CODEX = ("You've hit your usage limit on your current plan. "
                "Try again at Nov 22nd, 2026 1:12 AM")
SALIDA_OPENCODE = "OpenCode Go weekly usage limit reached"


class CuotaAgotadaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        self.home = os.path.join(self.tmp.name, "codex-home")
        os.makedirs(self.root)
        os.makedirs(self.home)
        self.codex_mod = puerto.cargar(ADAPTERS, "codex")
        self.opencode_mod = puerto.cargar(ADAPTERS, "opencode")

    # -- candado 1 -------------------------------------------------------
    def test_codex_lee_la_hora_y_opencode_cae_al_umbral(self):
        codex = self.codex_mod.crear(self.root)
        hora = codex.cuota_agotada(SALIDA_CODEX)
        self.assertIsNotNone(hora)
        self.assertIsNotNone(hora.tzinfo)
        self.assertEqual((hora.year, hora.month, hora.day, hora.hour, hora.minute),
                         (2026, 11, 22, 1, 12))
        self.assertIsNone(codex.cuota_agotada("sin problema"))

        ahora = datetime.datetime(2026, 11, 23, 10, 0, tzinfo=UTC)
        opencode = self.opencode_mod.crear(self.root)
        minutos = umbrales.cuota_reanudar
        self.assertEqual(opencode.cuota_agotada(SALIDA_OPENCODE, ahora),
                         ahora + datetime.timedelta(minutes=minutos))
        self.assertIsNone(opencode.cuota_agotada("sin problema", ahora))

    # -- candado 5 -------------------------------------------------------
    def test_texto_de_proveedor_solo_en_el_adapter(self):
        nucleo = Path(HERE).parent
        for nombre in (script("harness"), script("umbrales"),
                       script("wake_nucleo"), script("lanzar")):
            texto = (nucleo / nombre).read_text(encoding="utf-8").lower()
            self.assertNotIn("usage limit", texto, nombre)
        self.assertIn("usage limit", (nucleo / ".." / "adapters" / "codex" /
                                      "harness.py").read_text(encoding="utf-8").lower())
        self.assertIn("usage limit reached", (nucleo / ".." / "adapters" / "opencode" /
                                              "harness.py").read_text(encoding="utf-8").lower())


if __name__ == "__main__":
    unittest.main()
